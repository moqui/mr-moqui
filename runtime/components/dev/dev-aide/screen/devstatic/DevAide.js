/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * The Dev AIDE Workspace client (plans/archive/design-dev-aide.md 4 and 5): m-dev-workspace, the IDE of a root (a repository or a
 * plain directory): the repository bar (root, branch, ahead and behind, Fetch, Pull, Push, Commit, Publish), the Code tab
 * (the file tree with git status, Search, the editor tabs in CodeMirror with the file status strip, Problems, the status
 * bar), Changes (staged, changes, untracked; stage, unstage, discard, diff; the commit form with the task trailer) and
 * Commits. It talks to the transitions of DevAide/Workspace.xml. A save that finds the file changed on disk opens
 * Compare; a reload report (the DevReload notification) refreshes the tree and the status and the clean tabs, and marks
 * a tab with edits "Changed on disk". Unsaved text is kept in the browser (IndexedDB) by root and path until saved.
 * On a shared dev server each tab of a file the user may write is co-edited with the others who have it open
 * (DevAideCoedit.js, F15: their carets and selections by name; Save stays each user's, by hash); with the editor
 * setting typeCheck a server script's tab is checked by TypeScript in a worker (DevAideTypes.js, 5.4).
 *
 * The pure parts are moqui.devAide.pure, which test/client/pages/DevAide.page.js runs in the page.
 */
(function (root) {
    "use strict";

    const moqui = root.moqui || (root.moqui = {});
    if (!moqui.l10n) moqui.l10n = { localize: (text) => text };
    const devAide = moqui.devAide = moqui.devAide || {};

    // ---- pure parts ----

    const pure = devAide.pure = {};

    // The open tabs of a root: open (or focus) a path, mark it dirty, close it; the active tab after a close is its
    // neighbour.
    pure.openTab = (tabs, tab) => {
        const found = tabs.find((have) => have.path === tab.path);
        return found ? { tabs, active: found.path } : { tabs: tabs.concat([tab]), active: tab.path };
    };
    /** A notification's JSON payload, whether it came as the message or inside it. */
    pure.messageJson = (message) => {
        let body = message && (message.message !== undefined ? message.message : message);
        if (typeof body === "string") { try { body = JSON.parse(body); } catch (err) { return null; } }
        return body && typeof body === "object" ? body : null;
    };
    /** The user names of the other editors with `path` open. */
    pure.editorsOf = (editors, path) => (editors || []).filter((editor) => (editor.paths || []).indexOf(path) >= 0).map((editor) => editor.username);
    pure.closeTab = (tabs, path, active) => {
        const index = tabs.findIndex((tab) => tab.path === path);
        if (index < 0) return { tabs, active };
        const rest = tabs.slice(0, index).concat(tabs.slice(index + 1));
        const next = active !== path ? active : (rest[index] || rest[index - 1] || {}).path || null;
        return { tabs: rest, active: next };
    };
    pure.isDirty = (tab) => !!tab && tab.text !== tab.saved;
    // A server script, which the TypeScript check takes (DevAideTypes.js isScript): a JavaScript file under script/.
    pure.isScript = (path) => /(^|\/)script\/(.+\/)?[^/]+\.(js|qjs|mjs|cjs)$/i.test(String(path || ""));
    // A tab or any of its view's companion buffers has unsaved text.
    pure.isDirtyAll = (tab) => pure.isDirty(tab) || !!(tab && (tab.companions || []).some((buffer) => buffer.text !== buffer.saved));
    // The restart banner's word on a rebuild (6.5): where it stands, and whether Rebuild is offered (moq is there and no
    // build runs), and Restart (not while one runs).
    pure.rebuildNote = (rebuild) => {
        if (!rebuild) return "";
        if (rebuild.state === "running") return "Building in the Terminal (./moq build)…";
        if (rebuild.state === "succeeded") return "The build succeeded: restart to run it.";
        if (rebuild.state === "failed") return "The build failed (status " + rebuild.exitStatus + "): its output is in the Terminal.";
        if (rebuild.needed) return "A Rust change needs a rebuild first" + (rebuild.available ? "." : ": ./moq build.");
        return "";
    };
    pure.rebuildOffered = (rebuild) => !!(rebuild && rebuild.needed && rebuild.available && rebuild.state !== "running");

    // The changed files of a status as the Changes tab groups them.
    pure.groupChanges = (entries) => {
        const groups = { conflicts: [], staged: [], changes: [], untracked: [] };
        for (const entry of entries || []) {
            if (entry.conflicted) groups.conflicts.push(entry);
            else if (entry.untracked) groups.untracked.push(entry);
            else {
                if (entry.staged) groups.staged.push(entry);
                if (entry.unstaged) groups.changes.push(entry);
            }
        }
        return groups;
    };

    // The files of a reload report (absolute paths) that are in a root, relative to it: those it reloaded and the other
    // changed files it names (`changed`: a plan, a Rust source, a file outside every component), each once.
    pure.reloadedPaths = (report, rootPath) => {
        const prefix = String(rootPath || "").replace(/[\\/]+$/, "").replace(/\\/g, "/") + "/";
        const named = ((report && report.files) || []).map((file) => file.path).concat((report && report.changed) || []);
        return Array.from(new Set(named.map((path) => String(path || "").replace(/\\/g, "/"))))
            .filter((path) => path.startsWith(prefix))
            .map((path) => path.slice(prefix.length));
    };

    // The root element of an XML text (after the prolog and comments), for its schema digest.
    pure.rootElement = (text) => {
        const body = String(text || "").replace(/<\?[\s\S]*?\?>/g, "").replace(/<!--[\s\S]*?-->/g, "").replace(/<!DOCTYPE[^>]*>/i, "");
        const match = /<([A-Za-z][\w.-]*)/.exec(body);
        return match ? match[1] : null;
    };

    // The words of a service or transition error answer.
    pure.errorText = (error) => {
        // an answer's json, or an error thrown as `{ errors }`
        const json = error && (error.json || (error.errors ? error : null));
        const errors = json && (json.errors || json.errorMessage || json.message);
        if (Array.isArray(errors) && errors.length) return errors.join("; ");
        if (typeof errors === "string" && errors) return errors;
        if (error && error.status) return "HTTP " + error.status + (error.statusText ? " " + error.statusText : "");
        return String((error && error.message) || error || "failed");
    };

    // A storage key of a user's state of a root (or of a service, its last Try) in the browser: another who signs in there has keys of their own, and so
    // has another server's page in the desktop client (scopedKey).
    const stateKeys = () => moqui.scopedKey("moqui.devAide.of.");
    pure.storageKey = (userId, rootId, what) => stateKeys() + encodeURIComponent(userId || "") + "|" + what + "." + rootId;
    // The key of a buffer's draft: a tab's by its path; a view's companion buffer by its path in its tab's (`owner`), so
    // a companion and a tab of the same file keep drafts of their own.
    pure.draftKey = (userId, rootId, buffer) => pure.storageKey(userId, rootId, "draft:" + buffer.path + (buffer.owner ? "|in:" + buffer.owner : ""));
    // The name under the cursor for go to definition: the attribute value around `column` (0-based) of a line, else
    // the word of name characters there (letters, digits, . _ # : / -).
    pure.valueAt = (text, column) => {
        const quoted = /"([^"]*)"|'([^']*)'/g;
        let match;
        while ((match = quoted.exec(text))) {
            if (column > match.index && column < match.index + match[0].length) return match[1] !== undefined ? match[1] : match[2];
        }
        const name = /[A-Za-z0-9_.#:/-]/;
        let from = column, to = column;
        while (from > 0 && name.test(text[from - 1])) from--;
        while (to < text.length && name.test(text[to])) to++;
        return text.slice(from, to);
    };

    // The changed regions between two texts, by lines: a common prefix and suffix taken off, the rest by the longest common
    // subsequence of lines (a review's hunks: plans/archive/design-dev-aide.md 13.3).
    pure.hunks = (a, b) => {
        const x = String(a || "").split("\n");
        const y = String(b || "").split("\n");
        let start = 0;
        while (start < x.length && start < y.length && x[start] === y[start]) start++;
        let endX = x.length, endY = y.length;
        while (endX > start && endY > start && x[endX - 1] === y[endY - 1]) { endX--; endY--; }
        const m = x.slice(start, endX), n = y.slice(start, endY);
        if (!m.length && !n.length) return 0;
        if (m.length * n.length > 4000000) return 1;
        const table = Array.from({ length: m.length + 1 }, () => new Array(n.length + 1).fill(0));
        for (let i = m.length - 1; i >= 0; i--) for (let j = n.length - 1; j >= 0; j--)
            table[i][j] = m[i] === n[j] ? table[i + 1][j + 1] + 1 : Math.max(table[i + 1][j], table[i][j + 1]);
        let i = 0, j = 0, count = 0, inHunk = false;
        while (i < m.length || j < n.length) {
            if (i < m.length && j < n.length && m[i] === n[j]) { i++; j++; inHunk = false; continue; }
            if (!inHunk) { count++; inHunk = true; }
            if (j >= n.length || (i < m.length && table[i + 1][j] >= table[i][j + 1])) i++; else j++;
        }
        return count;
    };

    // ---- cards on a pan-and-zoom layer (D9): the Artifact Browser's and the entity view's member diagram ----

    // The places of the cards: `cards` is a list of { id, generation (0 the center, -n users, +n uses), parentId, anchor
    // (the parent row's offset from its card's top, or across in vertical), order (the parent row's index) }; `sizes`
    // the measured { width, height } by id. Columns are `gap` apart, cards in a column `space` apart. Vertical swaps the
    // axes: generations go down (uses) and up (users), cards across. Answers { id: { x, y, width, height } }.
    pure.browserLayout = (cards, sizes, options) => {
        const opts = Object.assign({ columnWidth: 280, gap: 80, space: 16, vertical: false }, options || {});
        const size = (id) => sizes[id] || { width: opts.columnWidth, height: 120 };
        const placed = {};
        const byGeneration = {};
        for (const card of cards) (byGeneration[card.generation] = byGeneration[card.generation] || []).push(card);
        const generations = Object.keys(byGeneration).map(Number).sort((a, b) => Math.abs(a) - Math.abs(b) || a - b);
        // along: the axis of the generations. Across, each a column width; down, each generation as tall as its tallest card
        const offsets = { 0: 0 };
        const deepest = (generation) => Math.max(0, ...(byGeneration[generation] || []).map((card) => size(card.id).height));
        for (const generation of generations.filter((g) => g !== 0)) {
            const inner = generation > 0 ? generation - 1 : generation + 1;
            if (!opts.vertical) offsets[generation] = generation * (opts.columnWidth + opts.gap);
            else offsets[generation] = generation > 0 ? offsets[inner] + deepest(inner) + opts.gap : offsets[inner] - deepest(generation) - opts.gap;
        }
        const along = (card) => offsets[card.generation] || 0;
        for (const generation of generations) {
            // in a column: the cards in the order of their parents' places, then of their rows
            const column = byGeneration[generation].slice().sort((a, b) => {
                const pa = a.parentId ? placed[a.parentId] : null, pb = b.parentId ? placed[b.parentId] : null;
                const at = (p) => (p ? (opts.vertical ? p.x : p.y) : 0);
                return at(pa) - at(pb) || (a.order || 0) - (b.order || 0);
            });
            let next = -Infinity;
            for (const card of column) {
                const own = size(card.id);
                const parent = card.parentId ? placed[card.parentId] : null;
                // a card from a row sits a little above the row, so the row is by the card's title; a side card at its parent
                const wanted = parent ? (opts.vertical ? parent.x : parent.y) + (card.anchor ? card.anchor - 12 : 0) : 0;
                const start = Math.max(wanted, next);
                const across = opts.vertical ? own.width : own.height;
                placed[card.id] = opts.vertical
                    ? { x: start, y: along(card), width: own.width, height: own.height }
                    : { x: along(card), y: start, width: own.width, height: own.height };
                next = start + across + opts.space;
            }
        }
        return placed;
    };

    // The connector from a parent card's row to a child card's near edge: a curve, as an SVG path. `from` is the parent
    // card's place and the row's offset in it; `to` the child's place; users lie before the parent (generation < 0).
    pure.connectorPath = (from, anchor, to, before, vertical) => {
        let x1, y1, x2, y2;
        if (vertical) {
            x1 = from.x + anchor; y1 = before ? from.y : from.y + from.height;
            x2 = to.x + to.width / 2; y2 = before ? to.y + to.height : to.y;
            const bend = (y2 - y1) / 2;
            return "M" + x1 + " " + y1 + " C" + x1 + " " + (y1 + bend) + " " + x2 + " " + (y2 - bend) + " " + x2 + " " + y2;
        }
        x1 = before ? from.x : from.x + from.width; y1 = from.y + anchor;
        x2 = before ? to.x + to.width : to.x; y2 = to.y + 16;
        const bend = (x2 - x1) / 2;
        return "M" + x1 + " " + y1 + " C" + (x1 + bend) + " " + y1 + " " + (x2 - bend) + " " + y2 + " " + x2 + " " + y2;
    };

    // ---- the Overview's map (plans/archive/Dev-HEMP.md 6, H8): the book's artifact diagram for one component ----

    // Fixed places on a pan-and-zoom layer, as the book draws them (book/figures/HempArtifactDiagram.svg at 2.4 times,
    // the cards sized for a count and a coverage line): no layout library. The groups' boxes, the role legend top right,
    // a card per artifact type in its role's colours, and the book's arrows, dashed where it dashes them, each from an
    // edge of one card to an edge of another. `join` is the book's AND gate: the Process Story with the Gap Description
    // feeds the Screen Outline, the System Interface, the Process Outline and the Data Statement. A card names its role's
    // short form too, which the legend spells out, so colour is not the only sign. Overview.qvue draws it, and the
    // client spec checks it with hempMapProblems.
    // hemp: dev-aide:outline/Overview
    pure.hempMap = {
        width: 1320,
        height: 1650,
        // the primary roles of the book's legend, and the Expert User whose Business Case it colours without naming
        roles: [
            { key: "BA", name: "Business Analyst", fill: "#bebffd", ink: "#0b006d" },
            { key: "UI", name: "UI Designer", fill: "#f3c2fe", ink: "#7e007e" },
            { key: "SA", name: "System Architect", fill: "#f4c1c2", ink: "#7e0000" },
            { key: "SD", name: "Software Developer", fill: "#cefdc1", ink: "#006400" },
            { key: "EU", name: "Expert User", fill: "#b2eefd", ink: "#052f6d" }
        ],
        legend: { x: 832, y: 24, width: 388, height: 184 },
        groups: [
            { title: "Requirements", x: 24, y: 24, width: 640, height: 520 },
            { title: "Design", x: 596, y: 577, width: 633, height: 830 },
            { title: "Implementation", x: 24, y: 577, width: 502, height: 480 },
            { title: "Business Implementation", x: 24, y: 1077, width: 502, height: 300 },
            { title: "Test Definition", x: 431, y: 1430, width: 798, height: 200 }
        ],
        // the dashed line between the user interface and the technical designs
        separator: [[612, 862], [1200, 862]],
        // a card is wide enough for its name on one line: Screen Flow Diagram, Functional Wireframe and the Low Level (Task)
        // Test Scenario are wider than the rest (Graphic Design and Screen Outline narrower to make room), or their names
        // were cut
        cards: [
            { name: "Requirement Statement", role: "BA", x: 139, y: 49, width: 392, height: 84 },
            { name: "Business Case", role: "EU", x: 235, y: 163, width: 200, height: 92 },
            { name: "Experience Story", role: "BA", x: 77, y: 273, width: 200, height: 92 },
            { name: "Process Story", role: "BA", x: 414, y: 273, width: 200, height: 92 },
            { name: "Actor Definition", role: "BA", x: 235, y: 383, width: 200, height: 92 },
            { name: "Gap Description", role: "BA", x: 752, y: 348, width: 200, height: 92 },
            { name: "Overlap Description", role: "BA", x: 752, y: 466, width: 200, height: 92 },
            { name: "Screen Flow Diagram", role: "UI", x: 775, y: 595, width: 240, height: 92 },
            { name: "Functional Wireframe", role: "UI", x: 800, y: 735, width: 229, height: 92 },
            { name: "Screen Outline", role: "UI", x: 1039, y: 735, width: 178, height: 92 },
            { name: "Graphic Design", role: "UI", x: 612, y: 759, width: 178, height: 92 },
            { name: "System Interface", role: "SA", x: 826, y: 878, width: 200, height: 92 },
            { name: "Data Mapping", role: "SA", x: 827, y: 1004, width: 200, height: 92 },
            { name: "Data Model", role: "SA", x: 620, y: 1104, width: 200, height: 92 },
            { name: "Process Outline", role: "SA", x: 984, y: 1116, width: 200, height: 92 },
            { name: "Data Statement", role: "SA", x: 984, y: 1243, width: 200, height: 92 },
            { name: "Initial Data", role: "SA", x: 630, y: 1272, width: 200, height: 92 },
            { name: "Screen", role: "SD", x: 174, y: 731, width: 200, height: 92 },
            { name: "Service & API", role: "SD", x: 174, y: 895, width: 200, height: 92 },
            { name: "End User Documentation", role: "UI", x: 125, y: 1108, width: 300, height: 92 },
            { name: "Deployment and Migration Plan", role: "SA", x: 125, y: 1226, width: 300, height: 92 },
            { name: "Low Level (Task) Test Scenario", role: "SA", x: 470, y: 1472, width: 300, height: 92 },
            { name: "High Level Test Scenario", role: "BA", x: 877, y: 1472, width: 260, height: 92 }
        ],
        join: { name: "and", x: 1076, y: 354, width: 72, height: 80 },
        arrows: [
            { from: "Actor Definition", to: "Experience Story", dashed: true, points: [[235, 429], [177, 429], [177, 365]] },
            { from: "Requirement Statement", to: "Process Story", points: [[514, 133], [514, 273]] },
            { from: "Process Story", to: "Actor Definition", points: [[450, 365], [450, 429], [435, 429]] },
            { from: "Experience Story", to: "Process Story", dashed: true, points: [[277, 319], [414, 319]] },
            { from: "Business Case", to: "Process Story", dashed: true, points: [[435, 209], [464, 209], [464, 273]] },
            { from: "Business Case", to: "Requirement Statement", dashed: true, points: [[335, 163], [335, 133]] },
            { from: "Process Story", to: "Overlap Description", dashed: true, points: [[514, 365], [514, 512], [752, 512]] },
            { from: "Process Story", to: "Gap Description", dashed: true, points: [[564, 365], [564, 394], [752, 394]] },
            { from: "Process Story", to: "and", points: [[614, 337], [1010, 337], [1010, 376], [1076, 376]] },
            { from: "Gap Description", to: "and", dashed: true, points: [[952, 394], [990, 394], [990, 412], [1076, 412]] },
            { from: "Process Story", to: "High Level Test Scenario", points: [[614, 295], [1300, 295], [1300, 1518], [1137, 1518]] },
            { from: "and", to: "Data Statement", points: [[1148, 362], [1284, 362], [1284, 1289], [1184, 1289]] },
            { from: "and", to: "Process Outline", points: [[1148, 380], [1268, 380], [1268, 1162], [1184, 1162]] },
            { from: "and", to: "System Interface", points: [[1148, 398], [1252, 398], [1252, 924], [1026, 924]] },
            { from: "and", to: "Screen Outline", points: [[1148, 416], [1236, 416], [1236, 781], [1217, 781]] },
            { from: "Screen Outline", to: "Screen Flow Diagram", dashed: true, points: [[1117, 735], [1117, 641], [1015, 641]] },
            { from: "Screen Outline", to: "Functional Wireframe", points: [[1039, 781], [1029, 781]] },
            { from: "Functional Wireframe", to: "Graphic Design", dashed: true, points: [[800, 797], [790, 797]] },
            { from: "System Interface", to: "Data Mapping", points: [[926, 970], [926, 1004]] },
            { from: "Data Statement", to: "Data Model", points: [[984, 1269], [940, 1269], [940, 1160], [820, 1160]] },
            { from: "Data Model", to: "Data Mapping", points: [[820, 1130], [900, 1130], [900, 1096]] },
            { from: "Screen Outline", to: "Data Mapping", points: [[1117, 827], [1117, 1036], [1027, 1036]] },
            { from: "Data Statement", to: "Initial Data", points: [[984, 1309], [830, 1309]] },
            { from: "Data Model", to: "Initial Data", points: [[720, 1196], [720, 1272]] },
            { from: "High Level Test Scenario", to: "Low Level (Task) Test Scenario", points: [[877, 1518], [770, 1518]] },
            { from: "Initial Data", to: "Low Level (Task) Test Scenario", points: [[700, 1364], [700, 1472]] },
            { from: "Data Mapping", to: "Low Level (Task) Test Scenario", points: [[827, 1076], [560, 1076], [560, 1472]] },
            { from: "Functional Wireframe", to: "Screen", points: [[800, 755], [374, 755]] },
            { from: "System Interface", to: "Service & API", points: [[826, 924], [374, 924]] },
            { from: "Screen", to: "Service & API", points: [[274, 823], [274, 895]] },
            { from: "Graphic Design", to: "Screen", points: [[612, 797], [374, 797]] },
            { from: "Screen Outline", to: "Screen", points: [[1057, 735], [1057, 713], [234, 713], [234, 731]] },
            { from: "Screen Flow Diagram", to: "Screen", points: [[775, 641], [204, 641], [204, 731]] },
            { from: "Process Outline", to: "Data Mapping", points: [[1044, 1116], [1044, 1064], [1027, 1064]] },
            { from: "Process Outline", to: "System Interface", points: [[1094, 1116], [1094, 948], [1026, 948]] },
            { from: "Data Mapping", to: "Service & API", points: [[827, 1030], [600, 1030], [600, 967], [374, 967]] }
        ]
    };

    // An arrow of the map as an SVG path: its points joined by straight lines.
    pure.hempArrowPath = (arrow) => "M" + arrow.points.map((point) => point[0] + " " + point[1]).join(" L");

    // The join of the map (the book's AND gate) as an SVG path: flat on its left, round on its right.
    pure.hempJoinPath = (join) => {
        const r = join.height / 2, flat = join.x + join.width - r;
        return "M" + join.x + " " + join.y + " L" + flat + " " + join.y + " A" + r + " " + r + " 0 0 1 " + flat + " " + (join.y + join.height) +
            " L" + join.x + " " + (join.y + join.height) + " Z";
    };

    // What is wrong with a map, as sentences (none for the Overview's): two cards closer than `gap` (8) or overlapping,
    // a card outside the map, an arrow end not on an edge of the card it names (or the join), an arrow's segment that is
    // not across or down, and a card's role that the legend does not name.
    pure.hempMapProblems = (map, gap) => {
        const space = gap == null ? 8 : gap;
        const problems = [];
        const nodes = map.cards.concat(map.join ? [map.join] : []);
        const byName = {};
        for (const node of nodes) byName[node.name] = node;
        for (let i = 0; i < nodes.length; i++) {
            const a = nodes[i];
            if (a.x < 0 || a.y < 0 || a.x + a.width > map.width || a.y + a.height > map.height) problems.push(a.name + " is outside the map");
            for (let j = i + 1; j < nodes.length; j++) {
                const b = nodes[j];
                if (a.x < b.x + b.width + space && b.x < a.x + a.width + space && a.y < b.y + b.height + space && b.y < a.y + a.height + space) {
                    problems.push(a.name + " and " + b.name + " overlap");
                }
            }
        }
        const onEdge = (node, point) => {
            const [x, y] = point;
            const across = x >= node.x && x <= node.x + node.width, down = y >= node.y && y <= node.y + node.height;
            return (across && (y === node.y || y === node.y + node.height)) || (down && (x === node.x || x === node.x + node.width));
        };
        for (const arrow of map.arrows) {
            const name = arrow.from + " to " + arrow.to;
            const from = byName[arrow.from], to = byName[arrow.to], points = arrow.points || [];
            if (!from || !to) { problems.push(name + " names no card"); continue; }
            if (points.length < 2) { problems.push(name + " has no line"); continue; }
            if (!onEdge(from, points[0])) problems.push(name + " does not start on " + arrow.from);
            if (!onEdge(to, points[points.length - 1])) problems.push(name + " does not end on " + arrow.to);
            for (let k = 1; k < points.length; k++) {
                if (points[k][0] !== points[k - 1][0] && points[k][1] !== points[k - 1][1]) problems.push(name + " has a slanted line");
            }
        }
        const named = (map.roles || []).map((role) => role.key);
        for (const card of map.cards) if (named.indexOf(card.role) < 0) problems.push("the legend does not name " + card.name + "'s role " + card.role);
        return problems;
    };

    // The map's cards with the Overview's counts (get#HempOverview's cards by name, as Hemp.js's overview rows carry
    // them): each with its role, its count and coverage lines, its screen and its section of the book.
    pure.hempCards = (map, rows) => {
        const byName = {};
        for (const row of rows || []) byName[row.name] = row;
        const roles = {};
        for (const role of map.roles) roles[role.key] = role;
        return map.cards.map((card) => {
            const row = byName[card.name] || {};
            return Object.assign({}, card, {
                roleName: roles[card.role] ? roles[card.role].name : "",
                fill: roles[card.role] ? roles[card.role].fill : "", ink: roles[card.role] ? roles[card.role].ink : "",
                countText: row.countText || "", coverageText: row.coverageText || "", changedText: row.changedText || "", splitText: row.splitText || "",
                url: row.url || "", bookUrl: row.bookUrl || ""
            });
        });
    };

    // The roles a phase panel of the Overview badges (Hemp.js PHASES' roles, by name): the book's legend and the QA
    // Technician, who reviews the implementation when there is one but makes no artifact of the diagram, so it is not
    // in hempMap's legend.
    pure.hempRoles = pure.hempMap.roles.concat([{ key: "QA", name: "QA Technician", fill: "#e6eef9", ink: "#3e628d" }]);

    // The Overview's Relationships tab: one hop of the book diagram from the artifact in focus, its inputs (incoming)
    // or its outputs. An arrow into the AND gate is followed through it: an input that reaches the focus with another
    // is joint, with the other inputs as its partners, and an output reached through it is joint with the focus's
    // partners; an arrow dashed before or after the gate is dashed. The words are the page's, so it can localize them.
    // hemp: dev-aide:outline/Overview#e42hw
    pure.hempConnections = (arrows, focus, incoming) => {
        const source = incoming ? "to" : "from";
        const target = incoming ? "from" : "to";
        const inputs = arrows.filter((item) => item.to === "and").map((item) => item.from);
        const connections = [];
        for (const edge of arrows.filter((item) => item[source] === focus)) {
            if (edge[target] !== "and") {
                connections.push({ name: edge[target], dashed: !!edge.dashed, joint: false, partners: [] });
                continue;
            }
            for (const branch of arrows.filter((item) => item[source] === "and")) {
                const name = branch[target];
                connections.push({ name, dashed: !!(edge.dashed || branch.dashed), joint: true,
                    partners: inputs.filter((input) => input !== (incoming ? name : focus)) });
            }
        }
        return connections;
    };

    // The Overview's url for a component, view and focus: the default view (phases) and a focus outside Relationships
    // are left off, so the url of the landing page stays the bare path.
    pure.overviewUrl = (base, { component, view, focus } = {}) => {
        const query = new URLSearchParams();
        if (component) query.set("component", component);
        if (view && view !== "phases") query.set("view", view);
        if (view === "relationships" && focus) query.set("focus", focus);
        const text = query.toString();
        return base + (text ? "?" + text : "");
    };

    // url with the component as its component parameter (Hemp.js's componentUrl); url as it is when either is empty.
    pure.withComponent = (url, component) => {
        if (!url || !component) return url;
        return url + (url.includes("?") ? "&" : "?") + "component=" + encodeURIComponent(component);
    };

    // The Overview's Coverage tab and its phase panels' footnotes: one question a phase, from the same counts as the
    // cards. A missing count (null) is distinct from a measured zero; a fraction only where the total is positive and
    // the measure is one of progress (not "without analysis" or "without a mapping", which count what is left).
    // hemp: dev-aide:outline/Overview#ect62
    pure.hempMeasures = (cards) => {
        const card = (name) => cards.find((item) => item.name === name) || {};
        const measures = [
            ["Requirements", "Business Case", "Activities linked to a business objective", true],
            ["ExistingSystem", "Gap Description", "Activities without analysis", false],
            ["UiDesign", "Screen Outline", "Gap activities covered by an outline", true],
            ["TechnicalDesign", "Data Mapping", "Fields without a data mapping", false],
            ["Implementation", "Screen", "Outlines with a finished screen", true],
            ["Review", "High Level Test Scenario", "Stories with a high level test scenario", true]
        ];
        return measures.map(([phase, name, label, progress]) => {
            const item = card(name);
            const finished = name === "Screen";
            const value = finished ? item.count : item.coverage;
            const total = finished ? card("Screen Outline").count : item.coverageOf;
            return {phase, name, label, value, total, fraction: progress && value != null && total > 0 ? value / total : null};
        });
    };

    // The visual views of a file tab (plans/archive/design-dev-aide.md 5.2): each matches the file's root element, and its script
    // loads on first use and registers its component. A view edits the tab's buffer by the operations of the lossless
    // XML layer, so Text and the view share one undo history and one Save.
    devAide.viewSpecs = devAide.viewSpecs || [];
    devAide.registerView = (spec) => {
        devAide.viewSpecs = devAide.viewSpecs.filter((have) => have.name !== spec.name).concat([spec]);
    };
    // The views of the dev-aide, whose scripts load on first use and register their components.
    devAide.registerView({ name: "entity", label: "Entity", roots: ["entities", "entity-facade-xml"], component: "m-dev-entity-view",
        script: "/devstatic/DevAideEntity.js", ready: () => !!devAide.entityViewRegistered });
    devAide.registerView({ name: "screen", label: "Screen", roots: ["screen", "screen-extend"], component: "m-dev-screen-view",
        script: "/devstatic/DevAideScreen.js", ready: () => !!devAide.screenViewRegistered });
    devAide.registerView({ name: "service", label: "Service", roots: ["services"], component: "m-dev-service-view",
        script: "/devstatic/DevAideService.js", ready: () => !!devAide.serviceViewRegistered });
    devAide.registerView({ name: "eca", label: "Rules", roots: ["secas", "eecas", "emecas", "gitecas"], component: "m-dev-eca-view",
        script: "/devstatic/DevAideService.js", ready: () => !!devAide.serviceViewRegistered });
    // a .qvue screen's Design view (11.4): by the file's extension, as it has no XML root; its sibling XML is a
    // companion buffer of the same tab, in Text .xml, so the tab is Design, Text .qvue and Text .xml
    devAide.registerView({ name: "qvue", label: "Design", textLabel: "Text .qvue", extensions: ["qvue"], component: "m-dev-qvue-view",
        script: "/devstatic/DevAideQvue.js", ready: () => !!devAide.qvueViewRegistered });
    devAide.registerView({ name: "qvue-xml", label: "Text .xml", extensions: ["qvue"], component: "m-dev-qvue-xml",
        script: "/devstatic/DevAideQvue.js", ready: () => !!devAide.qvueViewRegistered });
    // A screen in the screen builder (11.2): the entity view's "Show it on a form" and the like, by the reference's
    // other side (an index row with its root and path).
    devAide.openInBuilder = (ref) => {
        const other = (ref && ref.other) || ref || {};
        if (!other.rootId || !other.relativePath) return;
        root.location.href = "/qapps/dev/Implementation/Screens/Design?rootId=" + encodeURIComponent(other.rootId) + "&path=" + encodeURIComponent(other.relativePath);
    };
    // The views offered for a file: Text first (named by a view of its extension that says how), then each spec whose
    // roots take the file's root element.
    pure.viewsFor = (specs, path, element) => {
        const offered = [{ name: "text", label: "Text" }];
        const extension = (/\.([A-Za-z0-9]+)$/.exec(String(path || "")) || [])[1] || "";
        for (const spec of specs || []) {
            if ((spec.extensions || []).indexOf(extension.toLowerCase()) < 0) continue;
            offered.push({ name: spec.name, label: spec.label });
            if (spec.textLabel) offered[0].label = spec.textLabel;
        }
        if (extension.toLowerCase() !== "xml" || !element) return offered;
        for (const spec of specs || []) if ((spec.roots || []).indexOf(element) >= 0) offered.push({ name: spec.name, label: spec.label });
        return offered;
    };
    // The order Save all writes files in (5.7, 6.2): entities, then services, then ECA rules, then screens (a .qvue after
    // the XML screens, so its reload is checked against its XML as saved), then data and the rest, so a screen never
    // loads before its field.
    pure.kindRank = (path) => {
        const text = String(path || "");
        if (/\.qvue$/i.test(text)) return 3.5;
        if (/(^|\/)entity\//.test(text) && !/\.eecas\.xml$/.test(text)) return 0;
        if (/\.secas\.xml$|\.eecas\.xml$|\.emecas\.xml$|\.gitecas\.xml$/.test(text)) return 2;
        if (/(^|\/)service\//.test(text)) return 1;
        if (/(^|\/)screen(-extend)?\//.test(text)) return 3;
        return 4;
    };
    // The buffers to save, dirty ones only, in kind order.
    pure.saveOrder = (buffers) => (buffers || []).filter((buffer) => buffer && buffer.text !== buffer.saved)
        .map((buffer, index) => ({ buffer, index })).sort((a, b) => pure.kindRank(a.buffer.path) - pure.kindRank(b.buffer.path) || a.index - b.index)
        .map((entry) => entry.buffer);
    // The element of an outline at a path, or null.
    pure.outlineAt = (outline, path) => {
        let node = outline || null;
        for (const index of path || []) node = node && node.children ? node.children[index] || null : null;
        return node;
    };
    // The element a selection held, in an outline read again after an edit: the one now at its path when it is still of
    // its kind, else null (plans/ui-review-dev-aide-authoring.md DEVA-UI-002, where the properties kept the old values).
    pure.sameNodeIn = (outline, node) => {
        if (!node) return null;
        const now = pure.outlineAt(outline, node.path);
        return now && now.name === node.name ? now : null;
    };
    // The elements of an outline, depth first, each with its depth: what a view lists.
    pure.walkOutline = (outline, visit, depth) => {
        if (!outline) return;
        visit(outline, depth || 0);
        for (const child of outline.children || []) pure.walkOutline(child, visit, (depth || 0) + 1);
    };
    // The attribute of an outline element.
    pure.attr = (node, name) => {
        const found = node && (node.attrs || []).find((pair) => pair[0] === name);
        return found ? found[1] : undefined;
    };
    // The doc path of a link in a doc (plans/archive/Autodoc.md): the part after the Docs screen's path
    // (/qapps/dev/Artifacts/Doc/entity/a/B.md -> entity/a/B.md, its anchor and query left off), else null.
    pure.docPathOfLink = (href) => {
        const text = String(href || "");
        const at = text.indexOf("/Artifacts/Doc/");
        if (at < 0) return null;
        const path = text.slice(at + "/Artifacts/Doc/".length).split(/[?#]/)[0];
        return /\.md$/.test(path) ? decodeURIComponent(path) : null;
    };
    // The Workspace's transitions from the path of a Dev AIDE page (/qapps/dev/TechnicalDesign/DataModel/Edit -> /qapps/dev/Workspace).
    pure.workspaceBase = (path) => {
        const text = String(path || "");
        const at = text.lastIndexOf("/dev/");
        return (at >= 0 ? text.slice(0, at + 4) : text.replace(/\/[^/]*$/, "")) + "/Workspace";
    };
    // The view of a guided tool's page (GuidedEdit.qvue) from its path: the Data Model's Edit is the entity view,
    // Service & API's the service view, and the screen builder's Design the screen view.
    pure.guidedView = (path) => {
        const text = String(path || "");
        return /\/TechnicalDesign\/DataModel\//.test(text) ? "entity" : /\/Implementation\/Services\//.test(text) ? "service" : "screen";
    };

    // "Open on the server" (21.3): a page of the hosted repository from the server's templates (hosted.pages: file,
    // commit and branch, {repositoryPath} and {repositoryId} filled in and checked by the server to be its own pages),
    // each value encoded as path parts, a line only as a number (with no line, the line's fragment or query parameter
    // goes); null when the server offers no such page, a value is missing or does not fit, or the result is not under
    // the template's own address.
    pure.serverPage = (pages, kind, values) => {
        const template = pages && typeof pages[kind] === "string" ? pages[kind] : "";
        const prefix = template.split("{")[0];
        if (!/^https?:\/\/[^/?#]+\//i.test(prefix)) return null;
        const given = values || {};
        const path = (text) => String(text).split("/").map(encodeURIComponent).join("/");
        let url = template;
        const line = Math.floor(Number(given.line) || 0);
        url = line > 0 ? url.split("{line}").join(String(line))
            : url.replace(/#[^#]*\{line\}[^#]*$/, "").replace(/([?&])[A-Za-z]+=\{line\}(&|$)/, (all, before, after) => after ? before : "");
        const fill = { ref: given.ref, file: given.file, branch: given.branch, commitId: given.commitId };
        if (fill.commitId != null && !/^[0-9a-f]{4,64}$/i.test(String(fill.commitId))) return null;
        for (const [key, value] of Object.entries(fill)) {
            const mark = "{" + key + "}";
            if (!url.includes(mark)) continue;
            if (value == null || value === "") return null;
            url = url.split(mark).join(path(value));
        }
        return /\{[A-Za-z]+\}/.test(url) || !url.startsWith(prefix) ? null : url;
    };
    // The branch of the hosted remote that `upstream` names (origin/x for the remote origin: x), else "".
    pure.serverBranch = (upstream, remote) => {
        const text = String(upstream || "");
        return remote && text.startsWith(remote + "/") ? text.slice(remote.length + 1) : "";
    };

    // ---- the browser ----

    const store = {
        get(key) { try { const raw = root.localStorage && root.localStorage.getItem(key); return raw ? JSON.parse(raw) : null; } catch (err) { return null; } },
        set(key, value) { try { if (root.localStorage) { root.localStorage.setItem(key, JSON.stringify(value)); return true; } } catch (err) { /* no storage */ } return false; },
        drop(key) { try { if (root.localStorage) root.localStorage.removeItem(key); } catch (err) { /* no storage */ } }
    };
    // for the views: what they keep in the browser, by the same rules
    devAide.store = store;

    // The keys of the unsaved drafts kept in localStorage (`draftKey`: a browser's with no IndexedDB, and those pagehide
    // writes), which move to IndexedDB.
    pure.isDraftKey = (key) => {
        if (typeof key !== "string" || !key.startsWith(stateKeys())) return false;
        const of = key.slice(stateKeys().length);
        return of.slice(of.indexOf("|") + 1).startsWith("draft:");
    };
    // An earlier version's drafts, open tabs and last Tries, whose keys do not say whose they are: nobody is offered them, and they are
    // removed. Not Assist's hand-off of a proposal (`moqui.devAide.draft:component://...`, which WebrootAssistCanvas.js
    // writes for the builder to take).
    pure.isOwnerlessKey = (key) => typeof key === "string" && (["tabs.", "try.", "tryResult."].some((what) => key.startsWith("moqui.devAide." + what)) ||
        (key.startsWith("moqui.devAide.draft:") && !key.startsWith("moqui.devAide.draft:component://")));
    pure.draftKeysToMove = (keys) => (keys || []).filter(pure.isDraftKey);
    // Whether a draft from localStorage takes the place of the one IndexedDB has: when it has none, or an older one (a
    // draft without a time is the oldest).
    pure.draftNewer = (local, kept) => !kept || Number((local && local.at) || 0) > Number(kept.at || 0);
    // The trailer line a commit gets for a task's key, as the server writes it (git.rs trailer_line): Fixes #12 for an
    // issue by its number, a closing keyword as it is, else Task: KEY.
    pure.trailerOf = (key) => {
        const text = String(key || "").trim();
        if (/^#\d+$/.test(text)) return "Fixes " + text;
        if (/^(Fixes|Closes|Resolves) \S/.test(text)) return text;
        return "Task: " + text;
    };
    // A commit's body for Amend without the trailer the commit will get again: the last line only when it is exactly
    // the task's trailer; a line of the user's own ("Fixes typo") or another task's stays.
    pure.withoutTrailer = (body, task) => {
        const lines = String(body || "").replace(/\n+$/, "").split("\n");
        const last = (lines[lines.length - 1] || "").trim();
        const trailer = String(task || "").trim() ? pure.trailerOf(task) : null;
        if (last && last === trailer) lines.pop();
        return lines.join("\n").replace(/\n+$/, "");
    };
    // Publish's activity picker (plans/archive/Dev-HEMP.md H21) from get#PublishActivities: a checkbox for each
    // activity offered, its reference and sentence with why it was offered (file:line → artifact), all checked; and the
    // message with the files that gave no activity. The ones left checked go in the commit as Activity: trailers.
    pure.publishChoices = (offer) => {
        const activities = (offer && offer.activities) || [];
        const items = activities.map((activity) => ({
            value: activity.reference,
            label: activity.reference + (activity.sentence ? " · " + activity.sentence : "") + (activity.whyText ? " (" + activity.whyText + ")" : ""),
        }));
        const unmatched = (offer && offer.unmatched) || [];
        const shown = unmatched.slice(0, 5).join(", ") + (unmatched.length > 5 ? " and " + (unmatched.length - 5) + " more" : "");
        const parts = [activities.length ? "The activities the commit delivers, as Activity: trailers:" : "No activity was found for the changes."];
        if (offer && offer.error) parts[0] = "The activities could not be offered (" + offer.error + "): the commit names none.";
        if (unmatched.length) parts.push("No activity for " + unmatched.length + (unmatched.length === 1 ? " file: " : " files: ") + shown + ".");
        if (offer && offer.truncated) parts.push("A large change: not every file or artifact was looked at.");
        return { items, model: items.map((item) => item.value), message: parts.join(" ") };
    };
    // The editor settings (get#EditorSettings, the DEV_AIDE_EDITOR preference, 5.1) as m-code-editor takes them
    // (moqui.codeEditor.setSettings): the keys of the commands a user rebound, over CodeMirror's.
    pure.editorSettingsOf = (answer) => {
        const settings = Object.assign({}, (answer && answer.settings) || {});
        const keys = {};
        for (const row of (answer && answer.commands) || []) if (row.keys && row.keys !== row.defaultKeys) keys[row.command] = row.keys;
        settings.keys = keys;
        return settings;
    };
    // The Workspace's own commands as shell key map actions (moqui.keymap, scope "dev-aide"): the shell's KEYMAP
    // preference rebinds them by their action ({"dev-aide": {"devGotoFile": "Mod+E"}}) and its ? overlay lists them.
    // Save is set there alone: the text editor takes devSave's keys (codeMirrorKeys), so Mod-S, or what KEYMAP makes it,
    // saves in Text as in a visual view.
    // A shell key map's keys ("Mod+Shift+S", the chord "g s") as CodeMirror writes them ("Mod-Shift-s", "g s").
    pure.codeMirrorKeys = (keys) => String(keys || "").trim().split(/\s+/).filter((step) => step).map((step) => {
        const plus = step.length > 1 && step.endsWith("++");
        const parts = plus ? step.slice(0, -2).split("+").concat(["+"]) : step.split("+");
        const key = parts.pop();
        const name = key.length === 1 ? key.toLowerCase() : /^esc(ape)?$/i.test(key) ? "Escape" : key;
        return parts.concat([name]).join("-");
    }).join(" ");
    pure.WORKSPACE_KEYS = Object.freeze([
        { action: "devGotoFile", keys: "Mod+P", label: "Go to file", run: "openGoto" },
        { action: "devGotoArtifact", keys: "Mod+Shift+O", label: "Go to artifact", run: "openArtifactGoto" },
        { action: "devSearchFiles", keys: "Mod+Shift+F", label: "Search in files", run: "showSearch" },
        { action: "devSave", keys: "Mod+S", label: "Save", run: "saveCurrent" }
    ]);
    // The open buffers of the Workspace by root: each tab of `rootId`, and each companion buffer of a tab's view, in
    // whatever root it is.
    pure.openBuffers = (tabs, rootId) => {
        const out = [];
        for (const tab of tabs || []) {
            out.push({ rootId, path: tab.path, buffer: tab });
            for (const buffer of tab.companions || []) out.push({ rootId: buffer.rootId || rootId, path: buffer.path, buffer });
        }
        return out;
    };
    // What Replace sends of a preview (replace#Files, 4.3) of `rootId`: each file's chosen matches with the hash its
    // preview read. A file the user may not write is left out, and one open with unsaved changes, in a tab or as a view's
    // companion buffer, is refused here (the buffer would lose its edit or the replace): save or close it, then preview
    // again.
    pure.replaceRequest = (preview, tabs, rootId) => {
        const dirty = new Set(pure.openBuffers(tabs, rootId).filter((open) => open.rootId === rootId && pure.isDirty(open.buffer))
            .map((open) => open.path));
        const files = [];
        const refused = [];
        for (const file of (preview && preview.files) || []) {
            const chosen = (file.matches || []).filter((hit) => hit.chosen !== false).map((hit) => hit.index);
            if (!chosen.length || file.refused) continue;
            if (dirty.has(file.path)) {
                refused.push({ path: file.path, reason: "it has unsaved changes in its tab: save or close it, then preview again" });
                continue;
            }
            files.push({ path: file.path, hash: file.hash, matches: chosen });
        }
        return { files, refused, count: files.reduce((sum, file) => sum + file.matches.length, 0) };
    };
    // Where a file the server names by its full path is in the Workspace: the root of `roots` whose path is the longest
    // prefix of it, and the path relative to that root (in no root: no rootId and no relativePath, and it opens nothing).
    pure.rootPlace = (path, roots) => {
        const file = String(path || "").replace(/\\/g, "/");
        const base = (roots || []).filter((root) => root && root.path)
            .map((root) => ({ id: root.id, prefix: String(root.path).replace(/\\/g, "/").replace(/\/+$/, "") + "/" }))
            .sort((a, b) => b.prefix.length - a.prefix.length)
            .find((candidate) => file.startsWith(candidate.prefix));
        return { rootId: base ? base.id : "", relativePath: base ? file.slice(base.prefix.length) : "" };
    };
    // A save's problems that are about another file than the one saved (rootId, path): the HEMP links elsewhere whose
    // target the save removed (H32), taken once by the save, which the editor's check of this buffer never finds again.
    // They stay in Problems beside the check's until the file is saved again.
    pure.otherFileProblems = (problems, roots, rootId, path) => (problems || []).filter((problem) => {
        if (!problem.path) return false;
        const place = pure.rootPlace(problem.path, roots);
        return !(place.rootId === rootId && place.relativePath === path);
    });
    // A row of Problems: where it is (the file's path in its root, named only when it is not the open file) and what
    // opening it opens, the file at the line.
    pure.problemPlace = (problem, roots, rootId, path) => {
        const place = problem.path ? pure.rootPlace(problem.path, roots) : { rootId, relativePath: path };
        const other = !!problem.path && !(place.rootId === rootId && place.relativePath === path);
        const file = other ? (place.relativePath || String(problem.path)) : "";
        return { file, rootId: place.rootId, relativePath: place.relativePath, line: problem.line || 0,
            name: (file || path) + (problem.line ? ":" + problem.line : "") };
    };
    // The HEMP links and tags a pull broke (pull#Remote's brokenHempLinks, plans/archive/Dev-HEMP.md §3.5, H32) as
    // items of the References panel: what each names and the target the pull removed or renamed, worded as a save's
    // problem is, and where it is. The links come from the whole index, so a pull of an upstream root breaks links in
    // the site's: each is placed in its root (pure.rootPlace).
    pure.brokenHempLinks = (links, roots) => {
        return (links || []).map((link) => {
            const path = String(link.path || "").replace(/\\/g, "/");
            const base = pure.rootPlace(path, roots);
            const relativePath = base.relativePath;
            const where = (relativePath || path) + ":" + (link.line || 0);
            const target = String(link.target || "").replace(/^[^:]*:/, "");
            const moved = (link.movedTo || []).length ? "; moved to " + link.movedTo.join(" or ") + "?" : "";
            const label = (link.refType === "hemp-tag" ? "the tag" : "the link") + " names " + link.toName +
                ", which the pull removed or renamed" + (target ? " (" + target + ")" : "") + moved;
            return { label, name: where, caption: link.refType + " · " + where, short: where + " " + link.toName,
                rootId: base.rootId, relativePath, line: link.line || 0 };
        });
    };

    // The unsaved drafts (a whole file each, by user, root and path) in IndexedDB, where a few large files do not fill the
    // origin's few MB of localStorage: store's API, each call a promise (set and drop answer whether they were written).
    // With no IndexedDB (a private window, blocked site data) they stay in localStorage. An IndexedDB opened takes in
    // the drafts localStorage has, each only where IndexedDB has none or an older one (each draft has its time, `at`),
    // and removes them there once they are in; a move that fails leaves them in localStorage for the next load. pagehide
    // writes the dirty drafts to localStorage too, since the browser may end an IndexedDB write as the page goes.
    // `factory` is the IndexedDB to use (a test's; null for none), else the page's.
    devAide.makeDrafts = (name, factory) => {
        let opened = null;
        const each = (db, mode, work) => new Promise((resolve, reject) => {
            const tx = db.transaction("drafts", mode);
            const request = work(tx.objectStore("drafts"));
            tx.oncomplete = () => resolve(request ? request.result : undefined);
            tx.onerror = () => reject(tx.error);
            tx.onabort = () => reject(tx.error);
        });
        const localKeys = () => {
            const keys = [];
            try {
                const local = root.localStorage;
                if (local) for (let index = 0; index < local.length; index++) keys.push(local.key(index));
            } catch (err) { return []; }
            return keys;
        };
        // an earlier version's, in both places
        const dropOwnerless = (db) => {
            localKeys().filter(pure.isOwnerlessKey).forEach((key) => store.drop(key));
            return db ? each(db, "readwrite", (drafts) => {
                const all = drafts.getAllKeys();
                all.onsuccess = () => all.result.filter(pure.isOwnerlessKey).forEach((key) => drafts.delete(key));
                return null;
            }).catch((err) => console.warn("Dev AIDE: an earlier version's drafts were not removed", err)) : Promise.resolve();
        };
        // the drafts localStorage has, each put where IndexedDB's is absent or older, in one transaction; then removed
        // from localStorage
        const migrate = (db) => {
            const keys = pure.draftKeysToMove(localKeys());
            if (!keys.length) return Promise.resolve(0);
            const moving = keys.map((key) => [key, store.get(key)]).filter(([, value]) => value && typeof value.text === "string");
            let moved = 0;
            return each(db, "readwrite", (drafts) => {
                moving.forEach(([key, value]) => {
                    const kept = drafts.get(key);
                    kept.onsuccess = () => { if (pure.draftNewer(value, kept.result)) { drafts.put(value, key); moved++; } };
                });
                return null;
            }).then(() => { keys.forEach((key) => store.drop(key)); return moved; });
        };
        const open = () => opened || (opened = new Promise((resolve) => {
            let idb = null;
            try { idb = factory !== undefined ? factory : (root.indexedDB || null); } catch (err) { idb = null; }
            if (!idb) { resolve(null); return; }
            let request;
            try { request = idb.open(name, 1); } catch (err) { resolve(null); return; }
            request.onupgradeneeded = () => request.result.createObjectStore("drafts");
            request.onsuccess = () => resolve(request.result);
            request.onerror = () => resolve(null);
            request.onblocked = () => resolve(null);
        }).then((db) => dropOwnerless(db).then(() => db)).then((db) => db ? migrate(db).then(() => db, (err) => { console.warn("Dev AIDE: the drafts in localStorage were not moved", err); return db; }) : null));
        const stamped = (value) => Object.assign({}, value, { at: (value && value.at) || Date.now() });
        return {
            ready: () => open().then((db) => !!db),
            get(key) {
                return open().then((db) => db ? each(db, "readonly", (drafts) => drafts.get(key)).then((value) => value === undefined ? null : value) : store.get(key))
                    .catch(() => null);
            },
            set(key, value) {
                return open().then((db) => db ? each(db, "readwrite", (drafts) => drafts.put(stamped(value), key)).then(() => true) : store.set(key, stamped(value)))
                    .catch(() => false);
            },
            // and any copy pagehide left in localStorage, which the next load would take in
            drop(key) {
                store.drop(key);
                return open().then((db) => db ? each(db, "readwrite", (drafts) => drafts.delete(key)).then(() => true) : true)
                    .catch(() => false);
            },
            // pagehide's: a draft written to localStorage at once, for the next load to take in
            setNow: (key, value) => store.set(key, stamped(value)),
            close() { return (opened || Promise.resolve(null)).then((db) => { if (db) db.close(); opened = null; }); }
        };
    };
    const drafts = devAide.drafts = devAide.makeDrafts("moqui.devAide");

    // The Workspace starts with the shell's app drawer closed, for the editor's width; leaving puts it back as it was,
    // unless the user opened or closed it meanwhile (the shell's leftOpen changed while on the Workspace). The closing
    // is this page's: the QUASAR_LEFT_OPEN preference stays. Answers the function that puts it back.
    devAide.closeAppDrawer = (shell) => {
        if (!shell || !("leftOpen" in shell) || !shell.leftOpen) return () => {};
        shell.leftOpen = false;
        // watched from after the closing, so only the user's own change counts
        let changed = false;
        const stop = typeof shell.$watch === "function" ? shell.$watch("leftOpen", () => { changed = true; }) : null;
        return () => {
            if (stop) stop();
            if (!changed && !shell.leftOpen) shell.leftOpen = true;
        };
    };

    // Keep a preferred width independent of the frame. A smaller frame can temporarily narrow the
    // tree or stack it without replacing that preference or remounting the editor.
    pure.treeLayout = (available, minimum, preferred, narrow) => {
        const min = Math.max(200, Math.ceil(minimum)), max = Math.floor(available) - 480;
        return { min, max, stacked: narrow || max < min, width: Math.max(min, Math.min(preferred || 280, max)) };
    };
    const workspace = {
        name: "mDevWorkspace",
        // mode "guided" (D18): one artifact in its view, with no tree, tabs or repository bar
        props: { base: { type: String, required: true }, query: Object, mode: { type: String, default: "workspace" } },
        data() {
            return {
                roots: [], rootId: null, tier: "view", gitAvailable: false, upstreamEdits: false, shared: false,
                status: null, tab: "code", rail: "files", treeKey: 0, selected: null,
                tabs: [], active: null, cursor: { line: 1, column: 1 }, lastReload: "", restartNeeded: false,
                // a Rust change's rebuild (6.5): ./moq build in a host session of the Terminal, followed until it ends
                rebuild: { needed: false, available: false, sessionId: "", state: "", exitStatus: null },
                search: { query: "", regex: false, caseSensitive: false, pathFilter: "", results: [], running: false, truncated: false },
                // Replace across files (4.3): the replacement, the preview with what is chosen, and the last result
                replace: { open: false, text: "", preview: null, running: false, result: null },
                diff: null, commitForm: { summary: "", body: "", amend: false, signOff: false, skipHooks: false, task: "" },
                log: [], commitDetail: null, goto: { open: false, filter: "", files: [], loading: false, error: "" }, busy: "", schemas: {},
                refs: { title: "", items: [], loading: false }, artifactGoto: { open: false, text: "", results: [], loading: false, error: "" },
                // an agent's change set under review (?review=<approvalId>): its files with their texts on disk and as proposed
                review: null, editorView: null, viewsLoaded: {},
                treeAvailable: 0, treeMinimum: 280, treePreferred: 0, treeDragging: false,
                narrow: !!(root.innerWidth && root.innerWidth < 1024), offReload: null, reloadTimer: null,
                // shared mode (D19): the other users with files of this root open
                editors: [],
                // the editor setting typeCheck: a server script's tab checked by TypeScript (5.4)
                typeCheck: false,
                // the reload log (plans/archive/Dev-HEMP.md H16): what each save or outside edit reloaded, and its
                // problems
                reloadLog: { rows: [], loading: false, error: "" },
                // the task panel (14): the user's open tasks from their source, and the open issues of the root's
                // hosted repository (21.6)
                taskList: { tasks: [], loading: false, error: "", sourceLabel: "", issues: [], issueProjects: [], numbered: false,
                    repositoryPath: "", issuesError: "" },
                // git depth (P8): Branches, Tags and Stashes under Advanced; a running network command's last line; the
                // diff's hunks; the conflicted file open in the conflict view; the Commits tab's paging and path
                advanced: !!store.get("advanced"), progress: null, hunks: null, conflictPath: null, gitLoaded: false,
                // the checks of the commits shown (21.5), the commit whose checks are open, and the agreement (21.7)
                logStates: {}, checksCommit: null, agreement: null,
                logPage: 0, logMore: false, logPath: "", tree: null,
                // a hosted root (4.10): whether the user may commit to its branch, and why not
                hostedInfo: null
            };
        },
        computed: {
            root() { return this.roots.find((item) => item.id === this.rootId) || null; },
            // the repository a connected group server hosts for this root's remote (21.3), and whether the user may push there
            hosted() { return (this.root && this.root.hosted && this.root.hosted.repository) || null; },
            mayPush() { const access = this.hosted && this.hosted.access; return !access || !!(access.canCreate || access.canUpdate); },
            // "Open on the server" (21.3): the current file at its line on the branch the server has, and the open commit
            fileOnServer() {
                const hosted = this.hosted, tab = this.current;
                if (!hosted || !tab) return null;
                const ref = pure.serverBranch(this.status && this.status.upstream, this.root.hosted.remote) || hosted.defaultBranch;
                return pure.serverPage(hosted.pages, "file", { ref, file: tab.path, line: this.cursor && this.cursor.line });
            },
            commitOnServer() { return this.hosted && this.commitDetail ? pure.serverPage(this.hosted.pages, "commit", { commitId: this.commitDetail.id }) : null; },
            isGit() { return !!(this.root && this.root.kind === "git" && this.gitAvailable); },
            current() { return this.tabs.find((tab) => tab.path === this.active) || null; },
            groups() { return pure.groupChanges(this.status && this.status.entries); },
            changeCount() { return ((this.status && this.status.entries) || []).length; },
            siteChanges() { return ((this.status && this.status.entries) || []).filter((entry) => entry.site).length; },
            problems() { return (this.current && this.current.problems) || []; },
            gotoMatches() {
                const filter = this.goto.filter.toLowerCase();
                return this.goto.files.filter((path) => !filter || path.toLowerCase().indexOf(filter) >= 0).slice(0, 50);
            },
            canWrite() { return this.tier !== "view" && !this.narrow; },
            // What the upstream lock means and where it is turned off, for the lock icon and the upstream chip.
            upstreamHint() {
                if (this.upstreamEdits) return "Upstream: no site component is in this repository. Editing upstream components is on, so its files are editable; "
                    + "each edit is a fork every upgrade has to merge. Dev AIDE › Settings turns it off.";
                return "Upstream: no site component is in this repository, so its files are read only and are extended from a site component. "
                    + (this.tier === "full" ? "Dev AIDE › Settings has \"Allow editing upstream components\" to edit them in place, and the site components."
                        : "Editing them in place needs the full Dev AIDE tier; Dev AIDE › Settings has the site components.");
            },
            guided() { return this.mode === "guided"; },
            treeLayout() { return pure.treeLayout(this.treeAvailable, this.treeMinimum, this.treePreferred, this.narrow); },
            siteComponent() { const root = this.roots.find((item) => !item.upstream); return root ? ((root.components || []).find((c) => c.site) || {}).name : null; },
            currentViews() { return this.current ? pure.viewsFor(devAide.viewSpecs, this.current.path, pure.rootElement(this.current.saved || this.current.text)) : []; },
            currentSpec() { return this.current && this.current.view !== "text" ? devAide.viewSpecs.find((spec) => spec.name === this.current.view) || null : null; },
            currentContext() { return this.current ? this.viewContext(this.current) : null; },
            workspaceLink() {
                const tab = this.current;
                if (!tab) return this.base;
                return this.base + "?rootId=" + encodeURIComponent(this.rootId) + "&path=" + encodeURIComponent(tab.path) +
                    (tab.view !== "text" ? "&view=" + encodeURIComponent(tab.view) : "") + (tab.artifact ? "&artifact=" + encodeURIComponent(tab.artifact) : "");
            }
        },
        mounted() {
            // the drafts as last written (key: text, or null when dropped), and those being offered back: a draft is
            // not dropped while it is offered back
            this.draftsWritten = new Map();
            this.draftsOffered = new Set();
            const client = this.$root && this.$root.notificationClient;
            if (client && client.registerListener) {
                this.offReload = client.registerListener("DevReload", (message) => this.onReload(message));
                this.offPresence = client.registerListener("DevPresence", (message) => this.onPresence(message));
                this.offSaved = client.registerListener("DevSaved", (message) => this.onSaved(message));
                this.offProgress = client.registerListener("DevGitProgress", (message) => {
                    const line = pure.messageJson(message);
                    if (line && this.progress && line.operationId === this.progress.id) this.progress.line = line.line;
                });
            }
            this.presenceTimer = setInterval(() => this.tellPresence(true), 60000);
            this.onResize = () => { this.narrow = root.innerWidth < 1024; this.measureTree(); };
            if (!this.guided) {
                this.treeKeyName = moqui.scopedKey("moqui.devAide.treeWidth." + (this.$root.userId || ""));
                try { this.treePreferred = Number(root.sessionStorage.getItem(this.treeKeyName)) || 0; } catch (err) { /* session storage disabled */ }
                this.measureTree();
                this.treeObserver = new root.ResizeObserver(() => this.measureTree());
                this.treeObserver.observe(this.$refs.code);
                this.treeObserver.observe(this.$refs.railHead.firstElementChild);
            }
            root.addEventListener("resize", this.onResize);
            this.keysOff = this.registerKeys();
            this.loadEditorSettings();
            this.loadRoots();
            const assist = moqui.assist;
            if (assist) {
                // the editor in the Assist drawer's page state, and the actions on the code blocks of its answers
                assist.editorState = () => this.editorState();
                if (assist.codeActions) {
                    assist.codeActions.register({ key: "dev.insert", label: moqui.l10n.localize("Insert at cursor"), icon: "sym_o_input", run: (code) => this.insertCode(code, false) });
                    assist.codeActions.register({ key: "dev.replace", label: moqui.l10n.localize("Replace selection"), icon: "sym_o_find_replace", run: (code) => this.insertCode(code, true) });
                    assist.codeActions.register({ key: "dev.propose", label: moqui.l10n.localize("Propose as change"), icon: "sym_o_approval", run: (code, language) => this.proposeCode(code, language) });
                }
            }
            if (this.query && this.query.review) this.openReview(this.query.review);
            this.outlineTimers = {};
            // what a draft and the presence are made of: the paths and the texts, not the outlines and views (a deep
            // watch walked them on every keystroke); the drafts written half a second after the typing stops
            this.$watch(() => this.tabs.map((tab) => [tab.path, tab.text, tab.saved,
                (tab.companions || []).map((buffer) => [buffer.text, buffer.saved])]), () => {
                clearTimeout(this.rememberTimer);
                this.rememberTimer = setTimeout(() => this.remember(), 500);
                this.tellPresence(false);
            });
            this.rememberNow = () => { clearTimeout(this.rememberTimer); this.remember(); };
            // as the page goes the browser may end an IndexedDB write: the dirty drafts go to localStorage at once too,
            // and the next load takes them in
            this.onPageHide = () => { this.rememberNow(); this.rememberLocally(); };
            root.addEventListener("pagehide", this.onPageHide);
            // each view's hook after its Save all, by its tab; a view takes its own off when it unmounts
            this.saveHooks = new Map();
            if (!this.guided) this.restoreDrawer = devAide.closeAppDrawer(moqui.webrootVue);
        },
        beforeUnmount() {
            if (this.offReload) this.offReload();
            if (this.offPresence) this.offPresence();
            if (this.offSaved) this.offSaved();
            if (this.offProgress) this.offProgress();
            if (this.coeditSessions) this.coeditSessions.destroy();
            if (this.typeChecker) this.typeChecker.stop();
            clearInterval(this.presenceTimer);
            clearInterval(this.rebuildTimer);
            Object.values(this.outlineTimers || {}).forEach(clearTimeout);
            this.rememberNow();
            root.removeEventListener("pagehide", this.onPageHide);
            if (this.rootId) this.post("presence", { rootId: this.rootId, paths: [] }).catch(() => {});
            root.removeEventListener("resize", this.onResize);
            if (this.treeObserver) this.treeObserver.disconnect();
            if (this.restoreDrawer) this.restoreDrawer();
            this.unmounted = true;
            if (this.keysOff) this.keysOff();
            // the editor settings are the Workspaces': the next page's editors have CodeMirror's once the last one goes
            if (this.holdsSettings) {
                devAide.settingsHolders = Math.max(0, (devAide.settingsHolders || 1) - 1);
                if (!devAide.settingsHolders) this.setEditorSettings(null);
            }
            const assist = moqui.assist;
            if (assist) {
                if (assist.editorState) assist.editorState = null;
                if (assist.codeActions) ["dev.insert", "dev.replace", "dev.propose"].forEach((key) => assist.codeActions.remove(key));
            }
        },
        watch: {

            tab(name) { if (["branches", "tags", "stashes", "settings", "mergeRequests", "sessions"].indexOf(name) >= 0) this.loadGit(); },
            advanced(on) { store.set("advanced", on); if (!on && ["branches", "tags", "stashes"].indexOf(this.tab) >= 0) this.tab = "code"; },
            active() { this.remember(); },
            // a visual view reads the outline of the text as it changes, in Text or by its own operations
            "current.text"() { const tab = this.current; if (tab && tab.view !== "text") this.scheduleOutline(tab); }
        },
        methods: {
            t(text) { return moqui.t(text); },
            get(name, params) { return moqui.request(this.base + "/" + name, { params: params || {} }).then((result) => result.json || {}); },
            // reauth: a write of conf asks for a recent sign-in (docs/security/Recent-Auth.md) and is sent again
            post(name, params) { return moqui.request(this.base + "/" + name, { method: "POST", reauth: true, params: params || {} }).then((result) => result.json || {}); },
            measureTree() {
                const head = this.$refs.railHead, code = this.$refs.code;
                if (!head || !code.clientWidth) return;
                const style = root.getComputedStyle(head), side = root.getComputedStyle(head.parentElement);
                this.treeMinimum = head.firstElementChild.getBoundingClientRect().width +
                    parseFloat(style.paddingLeft) + parseFloat(style.paddingRight) + parseFloat(side.borderRightWidth) + parseFloat(side.borderLeftWidth);
                this.treeAvailable = code.clientWidth;
            },
            treeSave(width) {
                this.treePreferred = width;
                try { root.sessionStorage.setItem(this.treeKeyName, String(width)); } catch (err) { /* session storage disabled */ }
            },
            treeAdjust(event) {
                const {min, max, width} = this.treeLayout;
                const next = {ArrowLeft: width - 16, ArrowRight: width + 16, Home: min, End: max, Enter: 0}[event.key];
                if (next === undefined) return;
                event.preventDefault();
                this.treeSave(next === 0 ? 0 : Math.max(min, Math.min(next, max)));
            },
            treeStart(event) {
                if (!moqui.pointer.primary(event) || this.treeDragging) return;
                event.preventDefault();
                const initial = this.treePreferred, left = event.clientX, width = this.treeLayout.width;
                this.treeDragging = true;
                moqui.pointer.track(event, {
                    move: (x) => {
                        const {min, max} = this.treeLayout;
                        this.treePreferred = Math.max(min, Math.min(max, Math.round(width + x - left)));
                    },
                    cancel: () => { this.treeDragging = false; this.treePreferred = initial; },
                    end: () => { this.treeDragging = false; this.treeSave(this.treePreferred); }
                });
            },
            // Notes and failures at the bottom: at the app's top right they would cover the editor's toolbar (Save) while shown.
            fail(error) { this.busy = ""; this.$q.notify({ type: "negative", message: pure.errorText(error), timeout: 8000, position: "bottom-right" }); },
            openSettings() { root.location.assign("/qapps/dev/Settings"); },
            newComponent() { this.$root.setUrl("/qapps/dev/Repositories?_openDialog=DevAideCreateComponent"); },
            note(message, type) { this.$q.notify({ type: type || "positive", message, timeout: 4000, position: "bottom-right" }); },
            loadRoots() {
                // a file named by its location (component://…, as an agent names one): the server says its root and path
                return this.get("roots", this.query && this.query.location ? { file: this.query.location } : null).then((answer) => {
                    const query = answer.fileRootId ? Object.assign({}, this.query, { rootId: answer.fileRootId, path: answer.filePath }) : this.query;
                    this.roots = answer.roots || [];
                    this.tier = answer.tier || "view";
                    this.gitAvailable = !!answer.gitAvailable;
                    this.upstreamEdits = !!answer.upstreamEdits;
                    this.shared = !!answer.shared;
                    if (this.shared) this.syncCoedit();
                    const asked = query && query.rootId;
                    const site = this.roots.find((item) => !item.upstream);
                    this.selectRoot((asked && this.roots.find((item) => item.id === asked) ? asked : null) || (site || this.roots[0] || {}).id);
                    const view = query && query.view, artifact = query && query.artifact;
                    if (query && query.path) this.openFile(query.path, Number(query.line) || 0, false, { view, artifact });
                    else if (artifact) this.openArtifactId(artifact, view);
                    else if (query && query.page) this.openPage(query.page);
                }, this.fail);
            },
            selectRoot(id) {
                if (!id) return;
                if (id !== this.rootId && this.tabs.some((tab) => pure.isDirtyAll(tab))) {
                    // their drafts are in the browser already (remember): each is offered back when it opens again
                    this.remember();
                    this.note("Unsaved changes in " + ((this.roots.find((item) => item.id === this.rootId) || {}).label || this.rootId) + " are kept in this browser until you open them again", "info");
                }
                this.rootId = id;
                if (this.coeditSessions) this.coeditSessions.endAll();
                this.tabs = []; this.active = null; this.status = null; this.diff = null; this.log = []; this.commitDetail = null;
                this.treeKey++;
                if (this.rail === "tasks") this.loadTasks();
                const kept = store.get(pure.storageKey(this.$root.userId, id, "tabs"));
                if (kept && Array.isArray(kept.paths)) {
                    if (!this.guided) kept.paths.forEach((path) => this.openFile(path, 0, true));
                    this.active = kept.active || null;
                }
                this.refreshStatus();
                this.hostedInfo = null;
                const picked = this.roots.find((item) => item.id === id);
                if (picked && picked.kind === "hosted") this.get("hostedRoot", { rootId: id }).then((answer) => { if (this.rootId === id) this.hostedInfo = answer; }, () => {});
            },
            remember() {
                if (!this.rootId) return;
                if (!this.guided) store.set(pure.storageKey(this.$root.userId, this.rootId, "tabs"), { paths: this.tabs.map((tab) => tab.path), active: this.active });
                const written = this.draftsWritten || new Map();
                const pending = this.draftsPending || (this.draftsPending = new Map());
                const keep = (rootId, buffer) => {
                    const key = pure.draftKey(this.$root.userId, rootId, buffer);
                    if (this.draftsOffered && this.draftsOffered.has(key)) return;
                    const text = buffer.text !== buffer.saved ? buffer.text : null;
                    if ((written.has(key) && written.get(key) === text) || (pending.has(key) && pending.get(key) === text)) return;
                    // written once the write succeeds: a failed one is tried again at the next remember
                    pending.set(key, text);
                    (text !== null ? drafts.set(key, { base: buffer.base, text }) : drafts.drop(key)).then((ok) => {
                        if (pending.get(key) === text) pending.delete(key);
                        if (ok) written.set(key, text);
                    });
                };
                for (const tab of this.tabs) {
                    if (tab.loading) continue;
                    if (!this.guided) keep(this.rootId, tab);
                    // a view's companion buffers (the site's extend-entity, screen-extend, seed data) are kept too
                    for (const buffer of tab.companions || []) keep(buffer.rootId, buffer);
                }
            },
            // pagehide's copy of the dirty drafts in localStorage, written at once
            rememberLocally() {
                if (!this.rootId) return;
                const keep = (rootId, buffer) => {
                    const key = pure.draftKey(this.$root.userId, rootId, buffer);
                    // a draft offered back waits for the user's answer, as remember leaves it
                    if (this.draftsOffered && this.draftsOffered.has(key)) return;
                    if (buffer.text !== buffer.saved) drafts.setNow(key, { base: buffer.base, text: buffer.text });
                };
                for (const tab of this.tabs) {
                    if (tab.loading) continue;
                    if (!this.guided) keep(this.rootId, tab);
                    for (const buffer of tab.companions || []) keep(buffer.rootId, buffer);
                }
            },
            // The unsaved text an earlier visit left of `buffer`, offered back.
            offerDraft(buffer, rootId) {
                const key = pure.draftKey(this.$root.userId, rootId, buffer);
                this.draftsOffered.add(key);
                return drafts.get(key).then((draft) => {
                    if (!draft || typeof draft.text !== "string" || draft.text === buffer.text || buffer.readOnly) { this.draftsOffered.delete(key); return; }
                    // kept until the user answers (a remember meanwhile would drop it, the buffer being clean)
                    this.$q.dialog({
                        title: moqui.l10n.localize("Unsaved changes"), message: buffer.path + " has changes from an earlier visit that were not saved." +
                            (draft.base !== buffer.base ? " The file changed since." : "") + " Restore them?", cancel: { label: "Discard them" },
                        ok: { label: "Restore" }
                    }).onOk(() => { this.draftsOffered.delete(key); buffer.text = draft.text; })
                        .onCancel(() => { this.draftsOffered.delete(key); drafts.drop(key).then((ok) => { if (ok) this.draftsWritten.set(key, null); }); });
                }, () => { this.draftsOffered.delete(key); });
            },
            refreshStatus() {
                if (!this.isGit) { this.status = null; return Promise.resolve(); }
                return this.get("status", { rootId: this.rootId }).then((status) => {
                    this.status = status;
                    if (!this.commitForm.task && status.currentTask) this.commitForm.task = status.currentTask;
                    // the agreement of a hosted repository, asked of the server once per root (21.7)
                    if (this.hosted && (!this.agreement || this.agreement.rootId !== this.rootId)) this.loadAgreement();
                }, this.fail);
            },
            loadDir(path) {
                return this.get("list", { rootId: this.rootId, path }).then((answer) => answer.entries || []);
            },
            // ---- files and tabs ----
            openFile(path, line, quiet, how) {
                if (!path) return;
                how = how || {};
                const opened = pure.openTab(this.tabs, { path, text: "", saved: "", base: "", loading: true, problems: [], line: line || 0,
                    view: "text", artifact: how.artifact || "", page: how.page || "", outline: null, outlineError: "", companions: [],
                    collab: null, coedit: null, roomSavedHash: "" });
                this.tabs = opened.tabs;
                if (!quiet) this.active = opened.active;
                this.tab = "code";
                const tab = this.tabs.find((item) => item.path === path);
                // a tab open already, or being read: read once (a second answer would overwrite what was typed since)
                if (!tab.loading || tab.reading) {
                    if (line) tab.line = line;
                    if (how.artifact) tab.artifact = how.artifact;
                    // a tab kept from an earlier visit is still being read when a link asks for a view of its file: shown once it is here
                    if (how.view && tab.loading) tab.askedView = how.view;
                    else if (how.view) this.setView(tab, how.view);
                    return;
                }
                tab.reading = true;
                this.get("file", { rootId: this.rootId, path }).then((file) => {
                    tab.reading = false;
                    Object.assign(tab, {
                        loading: false, text: file.text || "", saved: file.text || "", base: file.hash, status: file.status || "",
                        readOnly: !!file.readOnly || !this.canWrite, readOnlyReason: file.readOnlyReason || (this.narrow ? moqui.l10n.localize("Read only below 1024 px") : ""),
                        binary: !!file.binary, lineEnding: file.lineEnding || "LF", component: file.component
                    });
                    this.offerDraft(tab, this.rootId);
                    this.syncCoedit();
                    this.loadSchema(tab);
                    this.loadThreads(tab);
                    this.takeDraft(tab, this.rootId);
                    const view = tab.askedView || how.view;
                    tab.askedView = "";
                    if (view && view !== "text") this.setView(tab, view);
                }, (error) => { tab.reading = false; this.tabs = pure.closeTab(this.tabs, path, this.active).tabs; this.fail(error); });
            },
            // An artifact by its id, opened in its file at its line (in a view when one is asked for).
            openArtifactId(artifactId, view) {
                this.get("artifactDetail", { artifactId }).then((answer) => {
                    const artifact = answer.artifact;
                    if (!artifact || !artifact.rootId) { this.note("No artifact " + artifactId + " in the Workspace's roots", "warning"); return; }
                    if (artifact.rootId !== this.rootId) this.selectRoot(artifact.rootId);
                    this.openFile(artifact.relativePath, artifact.line || 0, false, { view, artifact: artifact.id });
                }, this.fail);
            },
            // An app page in the screen builder (Open in screen builder, 11.2): its screen's file in the screen view, the
            // page's path and query kept on the tab for the canvas.
            openPage(page) {
                this.get("screenView", { page }).then((answer) => {
                    const base = answer.view && answer.view.base;
                    if (!base) { this.note("The screen of " + page + " is not in the Workspace's roots", "warning"); return; }
                    if (base.rootId !== this.rootId) this.selectRoot(base.rootId);
                    this.openFile(base.path, 0, false, { view: "screen", page });
                }, this.fail);
            },
            // The component:// location of a file of a root, as the screen-xml dialect names one.
            locationOf(rootId, path) {
                const item = this.roots.find((root) => root.id === rootId);
                if (!item) return "";
                const component = (item.components || []).filter((c) => !c.path || path === c.path || path.indexOf(c.path + "/") === 0)
                    .sort((a, b) => b.path.length - a.path.length)[0];
                return component ? "component://" + component.name + "/" + (component.path ? path.slice(component.path.length + 1) : path) : "";
            },
            // An agent's proposal opened in the builder (13.5): the draft of the file's location becomes its unsaved text.
            takeDraft(buffer, rootId) {
                const key = "moqui.devAide.draft:" + this.locationOf(rootId, buffer.path);
                const draft = store.get(key);
                if (!draft || typeof draft.text !== "string") return;
                store.drop(key);
                buffer.text = draft.text;
                this.note(moqui.l10n.localize("Opened with Assist's proposal, not saved: Save keeps it"), "info");
            },
            // ---- visual views (5.2) ----
            setView(tab, name) {
                if (!tab) return;
                if (name === "text" || !name) { tab.view = "text"; return; }
                const spec = devAide.viewSpecs.find((item) => item.name === name);
                if (!spec) { this.note("No " + name + " view", "warning"); return; }
                const ready = spec.ready ? spec.ready() : true;
                const loaded = ready ? Promise.resolve() : moqui.loadScript(spec.script, null, () => !!(spec.ready && spec.ready()));
                loaded.then(() => {
                    this.viewsLoaded[name] = true;
                    tab.view = name;
                    this.refreshOutline(tab);
                }, this.fail);
            },
            scheduleOutline(tab) {
                clearTimeout(this.outlineTimers[tab.path]);
                this.outlineTimers[tab.path] = setTimeout(() => this.refreshOutline(tab), 300);
            },
            refreshOutline(tab) {
                // the outline is of an XML file's elements; a .qvue's view reads its own
                if (!/\.xml$/i.test(tab.path)) return Promise.resolve();
                const text = tab.text;
                return this.post("outline", { text }).then((answer) => {
                    if (tab.text !== text) return;
                    tab.outline = answer.outline || null; tab.outlineError = "";
                }, (error) => { tab.outlineError = pure.errorText(error); });
            },
            // What a view of `tab` works with: its outline and digest come from the tab; apply runs XML operations on the
            // tab's buffer (one undo step of its editor) or on a companion buffer the view opened (the site's extension
            // file, a seed data file), and save is the tab's Save, which saves the companions too.
            viewContext(tab) {
                const vm = this;
                return {
                    tab, base: this.base, tier: this.tier, rootId: this.rootId, root: this.root, roots: this.roots,
                    site: this.siteComponent, canWrite: this.canWrite && !tab.readOnly, mayWrite: this.canWrite, upstreamEdits: this.upstreamEdits,
                    get: (name, params) => vm.get(name, params), post: (name, params) => vm.post(name, params),
                    schema: (element) => vm.schemaOf(element),
                    note: (message, type) => vm.note(message, type), fail: (error) => vm.fail(error),
                    apply: (ops, buffer) => vm.applyOps(tab, ops, buffer),
                    undo: () => vm.undo(tab), redo: () => vm.redo(tab),
                    outlineOf: (text) => vm.post("outline", { text }).then((answer) => answer.outline || null),
                    // the unsaved buffers (the tabs and their views' companions): what a Try in sim runs over (F14)
                    dirtyBuffers: () => pure.openBuffers(vm.tabs, vm.rootId).filter((open) => pure.isDirty(open.buffer) || open.buffer.missing)
                        .map((open) => ({ rootId: open.rootId, path: open.path, text: open.buffer.text })),
                    companion: (rootId, path, initialText) => vm.companion(tab, rootId, path, initialText),
                    save: () => vm.save(tab), onSaved: (hook) => {
                        vm.saveHooks.set(tab, hook);
                        return () => { if (vm.saveHooks.get(tab) === hook) vm.saveHooks.delete(tab); };
                    },
                    openFile: (path, line) => vm.openFile(path, line), openArtifact: (artifact) => vm.openArtifact(artifact),
                    openArtifactId: (id, view) => vm.openArtifactId(id, view), showText: () => { tab.view = "text"; },
                    showReferences: (artifact) => vm.showReferences(artifact)
                };
            },
            // The Text view's editor while it is on the page: a tab switch or Compare unmounts it, and its view is gone.
            liveEditorView() { const view = this.editorView; return view && view.dom && view.dom.isConnected ? view : null; },
            postOps(text, ops) { return this.post("xmlOp", { text, ops: JSON.stringify(ops) }); },
            applyOps(tab, ops, buffer) {
                if (!ops || !ops.length) return Promise.resolve();
                if (!buffer || buffer === tab) {
                    if (tab.readOnly) return Promise.reject(new Error(tab.readOnlyReason || "read only"));
                    const view = this.current === tab ? this.liveEditorView() : null;
                    let answered = null;
                    const post = (text, list) => this.postOps(text, list).then((answer) => { answered = answer; return answer; });
                    if (view && moqui.codeEditor) {
                        return moqui.codeEditor.applyXmlOps(view, ops, post).then((text) => {
                            tab.text = text;
                            if (answered && answered.outline) tab.outline = answered.outline;
                            return text;
                        });
                    }
                    return post(tab.text, ops).then((answer) => {
                        if (!answer || answer.text === undefined) throw new Error("no edits");
                        tab.text = answer.text;
                        if (answer.outline) tab.outline = answer.outline;
                        return answer.text;
                    });
                }
                return this.postOps(buffer.text, ops).then((answer) => {
                    if (!answer || answer.text === undefined) throw new Error("no edits");
                    buffer.undo.push(buffer.text); buffer.redo = [];
                    buffer.text = answer.text;
                    buffer.outline = answer.outline || null;
                    return answer.text;
                });
            },
            undo(tab) {
                // a co-edited tab's history is Yjs': this user's own edits, the editor shown or not
                if (tab && tab.collab && tab.collab.undoManager) { tab.collab.undoManager.undo(); return; }
                const CM = root.CodeMirror;
                if (this.current === tab && this.liveEditorView() && CM && CM.undo) CM.undo(this.liveEditorView());
            },
            redo(tab) {
                if (tab && tab.collab && tab.collab.undoManager) { tab.collab.undoManager.redo(); return; }
                const CM = root.CodeMirror;
                if (this.current === tab && this.liveEditorView() && CM && CM.redo) CM.redo(this.liveEditorView());
            },
            // A second buffer of a tab's view: a file in any root, made with `initialText` on its first save when missing.
            companion(tab, rootId, path, initialText) {
                const found = tab.companions.find((item) => item.rootId === rootId && item.path === path);
                if (found) return Promise.resolve(found);
                // one read of each, when two views of the tab ask for it at once (a .qvue's Design and Text .xml)
                const reading = (this.companionReads || (this.companionReads = new Map()));
                const key = tab.path + "|" + rootId + "|" + path;
                if (reading.has(key)) return reading.get(key);
                const read = this.get("file", { rootId, path, missingOk: true }).then((file) => {
                    const missing = !!file.missing;
                    const text = missing ? (initialText || "") : (file.text || "");
                    tab.companions.push({ rootId, path, owner: tab.path, text, saved: missing ? "" : text, base: missing ? "" : file.hash, missing,
                        readOnly: !!file.readOnly, readOnlyReason: file.readOnlyReason || "", outline: null, undo: [], redo: [] });
                    const buffer = tab.companions[tab.companions.length - 1];
                    this.offerDraft(buffer, rootId);
                    this.takeDraft(buffer, rootId);
                    return this.post("outline", { text: buffer.text }).then((answer) => { buffer.outline = answer.outline || null; return buffer; },
                        () => buffer);
                });
                reading.set(key, read);
                const done = () => reading.delete(key);
                read.then(done, done);
                return read;
            },
            loadSchema(tab) {
                if (!/\.xml$/i.test(tab.path)) return;
                const element = pure.rootElement(tab.text);
                if (!element) return;
                this.schemaOf(element).then((digest) => { tab.schema = digest; });
            },
            // The schema digest of a root element, read once for every tab and view.
            schemaOf(element) {
                if (this.schemas[element] !== undefined) return Promise.resolve(this.schemas[element]);
                return this.get("schema", { rootElement: element }).then((answer) => {
                    this.schemas[element] = answer.digest || null;
                    return this.schemas[element];
                }, () => { this.schemas[element] = null; return null; });
            },
            closeTab(path) {
                const tab = this.tabs.find((item) => item.path === path);
                const close = () => {
                    const next = pure.closeTab(this.tabs, path, this.active); this.tabs = next.tabs; this.active = next.active;
                    this.syncCoedit();
                    if (moqui.codeEditor && moqui.codeEditor.dropState) moqui.codeEditor.dropState(this.rootId + ":" + path);
                    clearTimeout(this.outlineTimers[path]); delete this.outlineTimers[path];
                    this.saveHooks.delete(tab);
                };
                if (pure.isDirtyAll(tab)) {
                    this.$q.dialog({ title: "Close " + path + "?", message: "Its changes are not saved.", cancel: true, ok: { label: "Close", color: "negative" } }).onOk(close);
                } else close();
            },
            lintOf(tab) {
                if (this.typeCheck && pure.isScript(tab.path)) return (text) => this.typeProblems(tab, text);
                if (!/\.xml$/i.test(tab.path)) return null;
                return (text) => this.post("check", { rootId: this.rootId, path: tab.path, text }).then((answer) => {
                    // the save's problems about other files stay beside this buffer's (pure.otherFileProblems)
                    if (tab.text === text) tab.problems = (answer.problems || []).concat(tab.saveProblems || []);
                    return answer.problems || [];
                });
            },
            // The TypeScript checker's problems of a script's buffer (DevAideTypes.js, loaded with the first one), in
            // Problems too; none when the checker could not run (said once).
            typeProblems(tab, text) {
                const ready = devAide.types && devAide.types.loaded ? Promise.resolve()
                    : moqui.loadScript("/devstatic/DevAideTypes.js", null, () => !!(devAide.types && devAide.types.loaded));
                return ready.then(() => {
                    if (!this.typeChecker) {
                        this.typeChecker = new devAide.types.Checker({ worker: "/devstatic/DevAideTsWorker.js",
                            compiler: "/libs/typescript/typescript.min.js", libs: "/libs/typescript/lib-es2023.js",
                            declarations: (knownHash) => this.get("typeDeclarations", knownHash ? { knownHash } : {}) });
                    }
                    return this.typeChecker.check(text);
                }).then((problems) => {
                    if (tab.text === text) tab.problems = problems;
                    return problems;
                }, (error) => {
                    if (!this.typeCheckFailed) { this.typeCheckFailed = true; this.note("The type check could not run: " + pure.errorText(error), "warning"); }
                    return [];
                });
            },
            // ---- co-editing (F15): each tab of a file the user may write, on its room, in shared mode ----
            syncCoedit() {
                if (!this.shared || this.guided) return;
                const client = this.$root && this.$root.notificationClient;
                if (!client || typeof client.send !== "function" || !moqui.coedit || !moqui.coedit.Provider) return;
                const loaded = devAide.coedit && devAide.coedit.loaded ? Promise.resolve()
                    : moqui.loadScript("/devstatic/DevAideCoedit.js", null, () => !!(devAide.coedit && devAide.coedit.loaded));
                loaded.then(() => {
                    if (this.unmounted) return;
                    if (!this.coeditSessions) {
                        const rootVm = this.$root || {};
                        const userId = rootVm.userId || "";
                        const name = rootVm.userFullName || rootVm.username || userId;
                        this.coeditSessions = new devAide.coedit.Sessions({ client, markRaw: root.Vue && root.Vue.markRaw,
                            user: { id: userId, name, color: moqui.coedit.userColor(userId || name) },
                            watch: (tab, fn) => this.$watch(() => tab.text, fn),
                            onDropped: (tab) => this.note(tab.path.split("/").pop() + ": the shared text of the others replaced your unsaved changes", "warning"),
                            onOtherBase: (tab) => this.note(tab.path.split("/").pop() + ": the shared text started from another version of the file than the one you opened; Save compares with the disk", "warning"),
                            onEnded: (tab, info) => this.note(tab.path.split("/").pop() + ": co-editing ended" + (info.message ? ": " + info.message : ""), "warning") });
                    }
                    this.coeditSessions.sync(this.rootId, this.tabs, !!(this.root && this.root.kind === "hosted"));
                }, (error) => console.error("Co-editing could not load; the files are edited alone", error));
            },
            coeditNote(tab) {
                if (!tab || !tab.coedit) return "";
                const peers = tab.coedit.peers || [];
                return peers.length ? "co-editing with " + peers.join(", ") : "co-editing";
            },
            save(tab) {
                tab = tab || this.current;
                if (!tab || tab.saving) return;
                const companions = (tab.companions || []).filter((buffer) => buffer.text !== buffer.saved);
                if (!companions.length) return this.saveTab(tab);
                // Save all of a view: the buffers by kind, the tab among them, then the view's hook
                const ordered = pure.saveOrder([tab].concat(companions));
                tab.saving = true;
                const reports = [];
                return ordered.reduce((chain, buffer) => chain.then(() => buffer === tab ? this.saveTab(tab, true) : this.saveCompanion(buffer).then((answer) => {
                    if (answer) reports.push(answer);
                })), Promise.resolve()).then(() => {
                    tab.saving = false;
                    const files = reports.map((answer) => ((answer.reload && answer.reload.files) || []).map((file) => file.summary).join("; ")).filter((text) => text);
                    if (files.length) this.lastReload = (this.lastReload ? this.lastReload + " · " : "Saved · ") + files.join(" · ");
                    const hook = this.saveHooks.get(tab);
                    if (hook) return hook(reports);
                }, (error) => { tab.saving = false; this.fail(error); });
            },
            saveCompanion(buffer) {
                return this.post("save", { rootId: buffer.rootId, path: buffer.path, text: buffer.text, baseHash: buffer.base }).then((answer) => {
                    if (answer.conflict) throw { errors: buffer.path + " changed on disk since the view read it; reopen the view" };
                    buffer.saved = buffer.text; buffer.base = answer.hash; buffer.missing = false;
                    if (answer.restart) this.restartNeeded = true;
                    if (answer.rebuild) this.needRebuild();
                    return answer;
                });
            },
            saveTab(tab, inAll, message) {
                if (!tab || tab.readOnly || (tab.saving && !inAll)) return Promise.resolve();
                if (tab.text === tab.saved) return Promise.resolve();
                // a hosted root (4.10): each Save is a commit, its message asked first ("Edit <path>" as given)
                if (this.root && this.root.kind === "hosted" && message === undefined) {
                    return new Promise((resolve) => this.$q.dialog({ title: "Commit to " + this.root.hostedBranch.branch,
                        prompt: { model: "Edit " + tab.path, type: "text" }, cancel: true, persistent: true })
                        .onOk((given) => resolve(this.saveTab(tab, inAll, String(given || "").trim())))
                        .onCancel(() => (inAll ? resolve(Promise.reject({ errors: "The commit was cancelled" })) : resolve())));
                }
                tab.saving = true;
                return this.post("save", { rootId: this.rootId, path: tab.path, text: tab.text, baseHash: tab.base, message: message || "" }).then((answer) => {
                    tab.saving = inAll;
                    if (answer.conflict) {
                        tab.conflict = { diskText: answer.diskText || "", diskHash: answer.diskHash };
                        // in a view's Save all, the buffers after it and the view's hook wait for Compare
                        if (inAll) throw { errors: tab.path + " changed on disk since it was opened: compare them, then save again" };
                        this.note(tab.path + " changed on disk since it was opened: compare them", "warning");
                        return;
                    }
                    tab.saved = tab.text; tab.base = answer.hash; tab.status = answer.status || ""; tab.conflict = null; tab.changedOnDisk = false;
                    tab.problems = answer.problems || [];
                    tab.saveProblems = pure.otherFileProblems(tab.problems, this.roots, this.rootId, tab.path);
                    const files = (answer.reload && answer.reload.files) || [];
                    const summary = files.map((file) => file.summary).join("; ");
                    this.lastReload = "Saved" + (summary ? " · " + summary : "") + (answer.reload ? " · " + answer.reload.millis + " ms" : "");
                    if (answer.restart) this.restartNeeded = true;
                    if (answer.rebuild) this.needRebuild();
                    this.note(this.lastReload, tab.problems.some((problem) => problem.severity === "error") ? "warning" : "positive");
                    this.treeKey++;
                    this.refreshStatus();
                    if (!inAll) { const hook = this.saveHooks.get(tab); if (hook) return hook([answer]); }
                }, (error) => { tab.saving = false; if (inAll) throw error; this.fail(error); });
            },
            keepMine(tab) { tab.base = tab.conflict.diskHash; tab.conflict = null; this.save(tab); },
            takeDisk(tab) { tab.text = tab.conflict.diskText; tab.saved = tab.conflict.diskText; tab.base = tab.conflict.diskHash; tab.conflict = null; tab.changedOnDisk = false; },
            reloadTab(tab) {
                return this.get("file", { rootId: this.rootId, path: tab.path }).then((file) => {
                    if (file.hash === tab.base) { tab.changedOnDisk = false; return; }
                    // co-edited: a save in the room (DevSaved names its hash), or the disk at the shared text, is the tab's
                    // new base; the shared text stays as it is
                    if (tab.collab && (file.hash === tab.roomSavedHash || devAide.coedit.lf(file.text) === devAide.coedit.lf(tab.text))) {
                        tab.saved = devAide.coedit.lf(file.text); tab.base = file.hash; tab.status = file.status || ""; tab.changedOnDisk = false; tab.conflict = null;
                        return;
                    }
                    if (pure.isDirty(tab)) { tab.changedOnDisk = true; tab.disk = { text: file.text || "", hash: file.hash }; return; }
                    tab.text = file.text || ""; tab.saved = tab.text; tab.base = file.hash; tab.status = file.status || ""; tab.changedOnDisk = false;
                }, () => { tab.changedOnDisk = true; });
            },
            useDisk(tab) {
                const disk = tab.disk || {};
                tab.text = disk.text || ""; tab.saved = tab.text; tab.base = disk.hash; tab.changedOnDisk = false;
            },
            compareDisk(tab) { tab.conflict = { diskText: (tab.disk && tab.disk.text) || "", diskHash: tab.disk && tab.disk.hash }; },
            // ---- shared mode (D19): who else has which files open, and their saves ----
            // told on every server, not only a shared one: the file watcher watches the open files outside the
            // components, so an edit from outside reaches their tabs
            tellPresence(always) {
                if (!this.rootId) return;
                const paths = this.tabs.map((tab) => tab.path);
                const key = this.rootId + "|" + paths.join("|");
                if (!always && key === this.presenceKey) return;
                this.presenceKey = key;
                this.post("presence", { rootId: this.rootId, paths }).then((answer) => { this.editors = answer.editors || []; }, () => {});
            },
            onPresence(message) {
                const answer = pure.messageJson(message);
                if (!answer || answer.rootId !== this.rootId) return;
                const me = this.$root && this.$root.userId;
                this.editors = (answer.editors || []).filter((editor) => editor.userId !== me);
            },
            onSaved(message) {
                const saved = pure.messageJson(message);
                if (!saved || saved.rootId !== this.rootId || !this.tabs.some((tab) => tab.path === saved.path)) return;
                const tab = this.tabs.find((item) => item.path === saved.path);
                if (tab.collab && saved.hash) { tab.roomSavedHash = saved.hash; if (!tab.saving) this.reloadTab(tab); }
                this.note(saved.path.split("/").pop() + " was saved by " + (saved.username || "another user"), "info");
            },
            editorsOf(path) { return pure.editorsOf(this.editors, path); },
            onReload(message) {
                const report = pure.messageJson(message);
                if (!this.root || !report) return;
                const paths = pure.reloadedPaths(report, this.root.path);
                if (!paths.length) return;
                if ((report.files || []).length) this.lastReload = report.files.map((file) => file.path.split(/[\\/]/).pop() + ": " + file.summary).join("; ");
                if (report.restart) this.restartNeeded = true;
                if (report.rebuild) this.needRebuild();
                for (const tab of this.tabs) if (paths.indexOf(tab.path) >= 0 && !tab.saving) this.reloadTab(tab);
                clearTimeout(this.reloadTimer);
                this.reloadTimer = setTimeout(() => { this.treeKey++; this.refreshStatus(); }, 300);
            },
            // ---- tree actions ----
            treeMenu(event) { this.selected = event.path; this.menuTarget = event; this.$refs.treeMenu && this.$refs.treeMenu.show(event.event); },
            ask(title, value) {
                return new Promise((resolve) => {
                    this.$q.dialog({ title, prompt: { model: value || "", type: "text" }, cancel: true }).onOk((answer) => resolve(answer && answer.trim()));
                });
            },
            folderOf(target) { return !target ? "" : (target.dir ? target.path : target.path.split("/").slice(0, -1).join("/")); },
            newFile(target) {
                const folder = this.folderOf(target);
                this.ask("New file", folder ? folder + "/" : "").then((path) => {
                    if (!path) return;
                    this.post("createFile", { rootId: this.rootId, path, text: "" }).then(() => { this.treeKey++; this.openFile(path); this.refreshStatus(); }, this.fail);
                });
            },
            newFolder(target) {
                const folder = this.folderOf(target);
                this.ask("New folder", folder ? folder + "/" : "").then((path) => {
                    if (path) this.post("createDirectory", { rootId: this.rootId, path }).then(() => { this.treeKey++; }, this.fail);
                });
            },
            renamePath(target) {
                if (!target) return;
                this.ask("Rename or move " + target.path, target.path).then((to) => {
                    if (!to || to === target.path) return;
                    this.post("rename", { rootId: this.rootId, path: target.path, to }).then(() => {
                        const tab = this.tabs.find((item) => item.path === target.path);
                        if (tab) tab.path = to;
                        if (this.active === target.path) this.active = to;
                        this.treeKey++; this.refreshStatus();
                    }, this.fail);
                });
            },
            deletePath(target) {
                if (!target) return;
                const plain = !this.isGit ? " " + moqui.l10n.localize("This directory has no git history, so it cannot be brought back.") : "";
                this.$q.dialog({ title: "Delete " + target.path + "?", message: (target.dir ? "The folder and what is in it." : "The file.") + plain, cancel: true,
                    ok: { label: "Delete", color: "negative" } }).onOk(() => {
                    const confirm = plain ? new Promise((resolve) => this.$q.dialog({ title: moqui.l10n.localize("Really delete it?"), message: target.path, cancel: true,
                        ok: { label: "Delete", color: "negative" } }).onOk(resolve)) : Promise.resolve();
                    confirm.then(() => this.post("delete", { rootId: this.rootId, path: target.path }).then(() => {
                        this.tabs = this.tabs.filter((tab) => tab.path !== target.path && tab.path.indexOf(target.path + "/") !== 0);
                        this.treeKey++; this.refreshStatus();
                    }, this.fail));
                });
            },
            copyPath(target) { if (target && root.navigator && root.navigator.clipboard) root.navigator.clipboard.writeText(target.path); },
            // ---- search and go to file ----
            runSearch() {
                // one search at a time: a second Enter waits for the first
                if (!this.search.query || this.search.running) return;
                this.search.running = true;
                this.get("search", { rootId: this.rootId, query: this.search.query, regex: this.search.regex, caseSensitive: this.search.caseSensitive,
                    pathFilter: this.search.pathFilter }).then((answer) => {
                    this.search.running = false; this.search.results = answer.results || []; this.search.truncated = !!answer.truncated;
                }, (error) => { this.search.running = false; this.fail(error); });
            },
            // ---- replace across files (4.3): a preview, the matches chosen, then Replace through the save pipeline ----
            replaceQuery() {
                return { rootId: this.rootId, query: this.search.query, replacement: this.replace.text, regex: this.search.regex,
                    caseSensitive: this.search.caseSensitive, pathFilter: this.search.pathFilter };
            },
            previewReplace() {
                if (!this.search.query || this.replace.running) return;
                const replace = this.replace;
                replace.running = true; replace.result = null;
                // Replace sends what this preview showed, whatever is typed since
                const query = this.replaceQuery();
                this.post("replaceFiles", query).then((answer) => {
                    replace.running = false;
                    const files = (answer.files || []).map((file) => Object.assign(file, {
                        matches: (file.matches || []).map((hit) => Object.assign(hit, { chosen: !file.refused })) }));
                    replace.preview = { query, files, truncated: !!answer.truncated, matchCount: answer.matchCount || 0 };
                }, (error) => { replace.running = false; this.fail(error); });
            },
            chooseFile(file, chosen) { for (const hit of file.matches) hit.chosen = chosen; },
            // A view's companion buffer read again from its file, when it has no unsaved text.
            reloadCompanion(buffer) {
                return this.get("file", { rootId: buffer.rootId, path: buffer.path, missingOk: true }).then((file) => {
                    if (pure.isDirty(buffer) || file.missing) return;
                    buffer.text = file.text || ""; buffer.saved = buffer.text; buffer.base = file.hash;
                    return this.post("outline", { text: buffer.text }).then((answer) => { buffer.outline = answer.outline || null; }, () => {});
                }, () => {});
            },
            applyReplace() {
                const replace = this.replace;
                const request = pure.replaceRequest(replace.preview, this.tabs, this.rootId);
                if (!request.files.length) {
                    replace.result = { replaced: [], refused: request.refused };
                    this.note(moqui.l10n.localize("Nothing chosen to replace"), "warning");
                    return;
                }
                this.$q.dialog({ title: "Replace " + request.count + " matches in " + request.files.length + " files?", cancel: true,
                    message: moqui.l10n.localize("Each file is saved, reloaded and checked as Save does."), ok: { label: "Replace", color: "primary" } }).onOk(() => {
                    replace.running = true;
                    this.post("replaceFiles", Object.assign({}, replace.preview.query, { files: JSON.stringify(request.files) })).then((answer) => {
                        replace.running = false; replace.preview = null;
                        replace.result = { replaced: answer.replaced || [], refused: request.refused.concat(answer.refused || []) };
                        // a replaced file's open buffers have no unsaved text (those were refused): each reads the file again
                        const replaced = new Set(replace.result.replaced.map((done) => done.path));
                        for (const open of pure.openBuffers(this.tabs, this.rootId)) {
                            if (open.rootId !== this.rootId || !replaced.has(open.path) || pure.isDirty(open.buffer)) continue;
                            if (this.tabs.indexOf(open.buffer) >= 0) this.reloadTab(open.buffer);
                            else this.reloadCompanion(open.buffer);
                        }
                        this.treeKey++; this.refreshStatus();
                    }, (error) => { replace.running = false; this.fail(error); });
                });
            },
            openGoto() {
                this.goto = { open: true, filter: "", files: [], loading: true, error: "" };
                const dialog = this.goto;
                return this.get("files", { rootId: this.rootId }).then((answer) => {
                    if (this.goto !== dialog) return;
                    dialog.files = answer.files || []; dialog.loading = false;
                }, (error) => {
                    if (this.goto !== dialog) return;
                    dialog.loading = false; dialog.error = pure.errorText(error);
                });
            },
            gotoFile(path) { if (!path || this.goto.loading) return; this.goto.open = false; this.openFile(path); },
            // ---- Assist on this page (plans/archive/design-dev-aide.md 13.4) ----
            editorState() {
                const tab = this.current;
                if (!tab) return null;
                const view = this.liveEditorView();
                let element = "", selection = "";
                if (view && view.state) {
                    const range = view.state.selection.main;
                    selection = view.state.sliceDoc(range.from, range.to).slice(0, 2000);
                    const line = view.state.doc.lineAt(range.head).text.trim();
                    const tag = /^<[A-Za-z][^>]*>?/.exec(line);
                    element = tag ? tag[0].slice(0, 200) : "";
                }
                return { root: this.rootId, path: tab.path, language: (tab.path.split(".").pop() || ""), view: tab.view || "text", artifact: tab.artifact || "",
                    unsaved: pure.isDirty(tab), element, line: this.cursor.line, selection, problems: (tab.problems || []).length };
            },
            insertCode(code, replace) {
                const view = this.liveEditorView();
                if (!view || !this.current || this.current.readOnly) { this.note(moqui.l10n.localize("Open a file you may edit first"), "warning"); return; }
                const range = view.state.selection.main;
                view.dispatch({ changes: { from: replace ? range.from : range.head, to: replace ? range.to : range.head, insert: code } });
            },
            proposeCode(code, language) {
                const tab = this.current;
                const where = tab ? " in " + this.rootId + ":" + tab.path : "";
                const fence = "```" + (language || "") + "\n" + code + "\n```";
                if (moqui.assist && moqui.assist.ask) moqui.assist.ask("Propose this as a change" + where + " with propose_edit:\n" + fence);
            },
            // ---- Review: an agent's change set, each file a merge of the disk's text and the proposal ----
            openReview(approvalId) {
                this.get("changeSet", { approvalId }).then((answer) => {
                    const files = (answer.files || []).map((file) => Object.assign({}, file, { text: file.proposedText, open: true }));
                    this.review = { approvalId, summary: answer.summary || "", status: answer.status, files, saving: false };
                    this.tab = "review";
                }, this.fail);
            },
            leaveReview() { this.review = null; this.tab = "code"; },
            saveReview() {
                const review = this.review;
                if (!review) return;
                review.saving = true;
                let total = 0, accepted = 0;
                const edited = [], saved = [];
                const writable = review.files.filter((file) => !file.conflict);
                const saveOne = (file) => {
                    const proposed = pure.hunks(file.diskText || "", file.proposedText);
                    const kept = pure.hunks(file.text, file.proposedText);
                    total += proposed;
                    accepted += Math.max(0, proposed - kept);
                    if (file.text !== file.proposedText) edited.push(file.path);
                    if (file.text === (file.diskText || "")) return Promise.resolve();
                    return this.post("save", { rootId: file.rootId, path: file.path, text: file.text, baseHash: file.diskHash || "" }).then((answer) => {
                        if (answer.conflict) throw { errors: file.path + " changed on disk while you reviewed it" };
                        saved.push(file.path);
                    });
                };
                writable.reduce((chain, file) => chain.then(() => saveOne(file)), Promise.resolve())
                    .then(() => this.post("completeReview", { approvalId: review.approvalId, accepted, total, edited: edited.join(","), saved: saved.join(",") }))
                    .then((answer) => {
                        this.note("Saved: " + (answer.review || saved.length + " files"));
                        this.review = null; this.tab = "code"; this.treeKey++; this.refreshStatus();
                    }, (error) => { review.saving = false; this.fail(error); });
            },
            // ---- the artifact index: go to definition (F12, Mod+click), references (Shift+F12), go to artifact ----
            editorExtensions() {
                return (CM) => [
                    CM.keymap.of([
                        { key: "F12", run: (view) => { this.goToDefinition(view, view.state.selection.main.head); return true; } },
                        { key: "Shift-F12", run: (view) => { this.findReferences(view, view.state.selection.main.head); return true; } }
                    ]),
                    CM.EditorView.domEventHandlers({
                        mousedown: (event, view) => {
                            if (!(event.ctrlKey || event.metaKey)) return false;
                            const pos = view.posAtCoords({ x: event.clientX, y: event.clientY });
                            if (pos == null) return false;
                            event.preventDefault();
                            this.goToDefinition(view, pos);
                            return true;
                        }
                    })
                ];
            },
            atPosition(view, pos) {
                const line = view.state.doc.lineAt(pos);
                return { line: line.number, word: pure.valueAt(line.text, pos - line.from) };
            },
            goToDefinition(view, pos) {
                const tab = this.current;
                if (!tab) return;
                const at = this.atPosition(view, pos);
                this.get("definition", { rootId: this.rootId, path: tab.path, line: at.line, word: at.word }).then((answer) => {
                    const artifact = answer.artifact;
                    if (!artifact) { this.note("No definition found for " + (at.word || "this line"), "warning"); return; }
                    this.openArtifact(artifact);
                }, this.fail);
            },
            problemPlace(problem) { return pure.problemPlace(problem, this.roots, this.rootId, this.current ? this.current.path : ""); },
            // a row of Problems: its file at its line, the open file's or another's (a link a save broke)
            openProblem(problem) { this.openArtifact(this.problemPlace(problem)); },
            openArtifact(artifact) {
                if (!artifact.rootId || !artifact.relativePath) { this.note(artifact.name + " is not in a root of the Workspace", "warning"); return; }
                if (artifact.rootId !== this.rootId) this.selectRoot(artifact.rootId);
                this.openFile(artifact.relativePath, artifact.line || 0);
            },
            findReferences(view, pos) {
                const tab = this.current;
                if (!tab) return;
                const at = this.atPosition(view, pos);
                this.refs = { title: "References", items: [], loading: true };
                this.get("definition", { rootId: this.rootId, path: tab.path, line: at.line, word: at.word }).then((answer) => {
                    const artifact = answer.artifact;
                    if (!artifact) { this.refs = { title: "No artifact at line " + at.line, items: [], loading: false }; return; }
                    this.showReferences(artifact);
                }, (error) => { this.refs.loading = false; this.fail(error); });
            },
            showReferences(artifact) {
                this.refs = { title: "Used by " + artifact.kind + " " + artifact.shortName, items: [], loading: true, artifactId: artifact.id };
                this.get("refs", { artifactId: artifact.id, direction: "in" }).then((answer) => {
                    this.refs.items = (answer.refs || []).map((entry) => ({
                        label: (entry.other ? entry.other.kind + " " + entry.other.shortName : entry.from),
                        caption: entry.refType + " · " + (entry.relativePath || entry.path || "").split("/").slice(-2).join("/") + ":" + entry.line +
                            (entry.calls ? " · " + entry.calls + " calls" : ""),
                        rootId: entry.rootId, relativePath: entry.relativePath, line: entry.line
                    }));
                    this.refs.loading = false;
                }, (error) => { this.refs.loading = false; this.fail(error); });
            },
            openArtifactGoto() { this.artifactGoto = { open: true, text: "", results: [], loading: false, error: "" }; },
            searchArtifacts() {
                const dialog = this.artifactGoto, text = dialog.text;
                dialog.results = []; dialog.error = "";
                if (!text || text.length < 2) { dialog.loading = false; return; }
                dialog.loading = true;
                return this.get("artifacts", { text, limit: 30 }).then((answer) => {
                    if (this.artifactGoto !== dialog || dialog.text !== text) return;
                    dialog.results = answer.artifacts || []; dialog.loading = false;
                }, (error) => {
                    if (this.artifactGoto !== dialog || dialog.text !== text) return;
                    dialog.loading = false; dialog.error = pure.errorText(error);
                });
            },
            gotoArtifact(artifact) { if (!artifact || this.artifactGoto.loading) return; this.artifactGoto.open = false; this.openArtifact(artifact); },
            // ---- changes and commits ----
            paths(entries) { return entries.map((entry) => entry.path).join(","); },
            stage(entries) { this.post("stage", { rootId: this.rootId, paths: this.paths(entries) }).then(() => this.refreshStatus(), this.fail); },
            unstage(entries) { this.post("unstage", { rootId: this.rootId, paths: this.paths(entries) }).then(() => this.refreshStatus(), this.fail); },
            discard(entries) {
                this.$q.dialog({ title: moqui.l10n.localize("Discard the changes?"), message: entries.map((entry) => entry.path).join("\n"), cancel: true,
                    ok: { label: "Discard", color: "negative" } }).onOk(() => this.post("discard", { rootId: this.rootId, paths: this.paths(entries) })
                    .then(() => { this.refreshStatus(); this.treeKey++; this.tabs.forEach((tab) => this.reloadTab(tab)); }, this.fail));
            },
            showDiff(entry, staged) {
                if (entry.conflicted || entry.letter === "U") { this.openConflict(entry.path); return; }
                this.conflictPath = null;
                this.get("diff", { rootId: this.rootId, path: entry.path, staged: !!staged }).then((answer) => {
                    this.diff = { path: entry.path, staged: !!staged, original: answer.original || "", modified: answer.modified || "" };
                }, this.fail);
                this.loadHunks(entry.path, !!staged);
            },
            loadHunks(path, staged) {
                this.hunks = null;
                if (!this.isGit) return;
                this.get("hunks", { rootId: this.rootId, path, staged }).then((answer) => {
                    this.hunks = { path, staged, list: answer.hunks || [], diffHash: answer.diffHash };
                }, () => { this.hunks = null; });
            },
            hunkLabel(hunk) { return pure.hunkLabel ? pure.hunkLabel(hunk, this.hunks && this.hunks.staged) : ""; },
            // one hunk staged, unstaged or discarded (4.5): git apply of its patch, checked against the diff read
            hunkWrite(kind, index) {
                const hunks = this.hunks;
                if (!hunks) return;
                const run = () => this.post(kind + "Hunks", { rootId: this.rootId, path: hunks.path, hunks: [index], diffHash: hunks.diffHash }).then(() => {
                    this.refreshStatus();
                    if (kind === "discard") this.tabs.filter((tab) => tab.path === hunks.path).forEach((tab) => this.reloadTab(tab));
                    this.showDiff({ path: hunks.path }, hunks.staged);
                }, (error) => { this.fail(error); this.showDiff({ path: hunks.path }, hunks.staged); });
                if (kind !== "discard") { run(); return; }
                this.$q.dialog({ title: moqui.l10n.localize("Discard this change?"), message: this.hunkLabel(hunks.list[index]), cancel: true,
                    ok: { label: "Discard", color: "negative" } }).onOk(run);
            },
            loadGit() {
                if (this.gitLoaded) return Promise.resolve();
                return moqui.loadScript("/devstatic/DevAideGit.js", null, () => !!devAide.gitRegistered).then(() => { this.gitLoaded = true; }, this.fail);
            },
            openConflict(path) { this.diff = null; this.hunks = null; this.loadGit().then(() => { this.conflictPath = path; }); },
            afterConflict() {
                this.tab = "changes";
                this.refreshStatus().then(() => {
                    const first = ((this.status && this.status.entries) || []).find((entry) => entry.conflicted);
                    if (first) this.openConflict(first.path);
                });
                this.treeKey++;
            },
            reloadTabs() { this.tabs.forEach((tab) => { if (!pure.isDirty(tab)) this.reloadTab(tab); }); this.treeKey++; },
            // ---- the reload log: the recent reloads of every root, newest first ----
            loadReloads() {
                this.reloadLog.loading = true;
                return this.get("reloads").then((answer) => {
                    this.reloadLog = { rows: answer.reloads || [], loading: false, error: "" };
                }, (error) => { this.reloadLog.loading = false; this.reloadLog.error = pure.errorText(error); });
            },
            // ---- the task panel (14) ----
            loadTasks() {
                this.taskList.loading = true;
                const rootId = this.rootId;
                return this.get("tasks", { rootId: rootId || "" }).then((answer) => {
                    // another root's answer, come late, is not this one's
                    if (rootId !== this.rootId) return;
                    this.taskList = { tasks: answer.tasks || [], loading: false, error: answer.error || "", sourceLabel: answer.sourceLabel || "",
                        issues: answer.issues || [], issueProjects: answer.issueProjects || [], numbered: !!answer.numbered,
                        repositoryPath: answer.repositoryPath || "", issuesError: answer.issuesError || "" };
                }, (error) => { if (rootId !== this.rootId) return; this.taskList.loading = false; this.taskList.error = pure.errorText(error); });
            },
            // Quick create (21.6): an issue filed in the tracker of the root's hosted repository, in its first linked project
            // unless another is picked
            createIssue() {
                const projects = this.taskList.issueProjects || [];
                this.$q.dialog({ title: "New issue in " + (this.taskList.repositoryPath || (this.hosted && this.hosted.repositoryPath) || "the repository"),
                    message: "Filed on the server as you" + (projects.length ? ", in " + (projects[0].projectName || projects[0].projectId) : "") + ". Its title:",
                    prompt: { model: "", type: "text" }, cancel: true, ok: { label: "Create" } }).onOk((title) => {
                    if (!String(title || "").trim()) return;
                    this.post("createIssue", { rootId: this.rootId, title, projectId: (projects[0] || {}).projectId || "" }).then((answer) => {
                        const issue = answer.issue || {};
                        this.note("Filed " + (issue.key || answer.taskId));
                        this.loadTasks();
                    }, this.fail);
                });
            },
            copyText(text) { if (root.navigator && root.navigator.clipboard) root.navigator.clipboard.writeText(text).then(() => this.note("Copied " + text)); },
            // an issue's key is #12 where the repository's issues have numbers (its commit gets Fixes #12), else the id
            useTask(task, current) {
                this.commitForm.task = task.key;
                if (current) this.setCurrentTask(); else { this.tab = "changes"; this.note("The next commit gets " + pure.trailerOf(task.key)); }
            },
            // a branch named for the task or issue by its id (the server links it), its commits getting its key
            taskBranch(task) {
                this.post("taskBranch", { rootId: this.rootId, taskId: task.taskId || task.key, title: task.title, trailer: task.key }).then((answer) => {
                    this.commitForm.task = task.key;
                    this.note("On " + answer.branch); this.refreshStatus(); this.reloadTabs();
                }, this.fail);
            },
            // the current task's trailer kept for this root (14)
            setCurrentTask() {
                this.post("setCurrentTask", { rootId: this.rootId, task: this.commitForm.task || "" }).then(() => {
                    this.note(this.commitForm.task ? "Current task: " + this.commitForm.task : "No current task");
                    this.refreshStatus();
                }, this.fail);
            },
            // Amend starts from the last commit's message
            amendChanged(on) {
                if (!on || this.commitForm.summary) return;
                this.get("log", { rootId: this.rootId, pageSize: 1 }).then((answer) => {
                    const last = (answer.commits || [])[0];
                    if (last) return this.get("commitInfo", { rootId: this.rootId, commitId: last.id });
                    return null;
                }).then((info) => {
                    if (!info || this.commitForm.summary) return;
                    const lines = String(info.message || "").split("\n");
                    this.commitForm.summary = lines[0] || "";
                    this.commitForm.body = pure.withoutTrailer(lines.slice(1).join("\n").replace(/^\n+/, ""),
                        this.commitForm.task || (this.status && this.status.currentTask) || "");
                }, this.fail);
            },
            commit(andPush) {
                this.busy = "commit";
                this.post("commit", Object.assign({ rootId: this.rootId }, this.commitForm)).then((answer) => {
                    this.busy = "";
                    this.note("Committed " + String(answer.commitId || "").slice(0, 9));
                    this.commitForm.summary = ""; this.commitForm.body = ""; this.commitForm.amend = false;
                    this.refreshStatus();
                    if (andPush) this.network("push");
                }, this.fail);
            },
            // a network command (fetch, pull, push, a tag's push, a prune) with its progress and Cancel (4.2)
            network(what, params) {
                this.busy = what;
                const id = "git-" + Date.now().toString(36) + "-" + Math.random().toString(36).slice(2, 7);
                this.progress = { id, what, line: "" };
                return this.post(what, Object.assign({ rootId: this.rootId, operationId: id }, params || {})).then((answer) => {
                    this.busy = ""; this.progress = null;
                    this.note((what.charAt(0).toUpperCase() + what.slice(1)) + " done" + (answer.output ? ": " + answer.output.trim().split("\n").pop() : ""));
                    // an upstream change that removed what the site extends: the upgrade checklist
                    if (answer.extensionsAffected) this.$q.notify({ type: "warning", timeout: 0, closeBtn: "Close",
                        message: "Extensions affected: " + answer.extensionsAffected, actions: [{ label: "Customizations", color: "white",
                            handler: () => { window.location.href = "/qapps/dev/Implementation/Customizations"; } }] });
                    // beside them, the HEMP links and tags whose target the pull removed or renamed: the first few, and Show lists them all
                    if (answer.hempLinksAffected) this.notifyBrokenHempLinks(answer.hempLinksAffected, pure.brokenHempLinks(answer.brokenHempLinks, this.roots));
                    this.refreshStatus(); this.treeKey++;
                    return answer;
                }, (error) => {
                    this.progress = null;
                    // a pull is fast-forward only: when the branch and its upstream both moved, offer to merge the upstream
                    const text = pure.errorText(error);
                    if (what === "pull" && /fast-forward|diverge/i.test(text) && this.status && this.status.upstream) {
                        this.busy = "";
                        this.$q.dialog({ title: "Your branch and " + this.status.upstream + " have both moved", message: "Merge " + this.status.upstream +
                            " into " + (this.status.branch || "this branch") + " with a merge commit? Conflicts, if any, open in Changes.", cancel: true,
                            ok: { label: "Merge" } }).onOk(() => this.mergeUpstream());
                        return null;
                    }
                    this.fail(error); throw error;
                });
            },
            notifyBrokenHempLinks(count, items) {
                this.$q.notify({ type: "warning", timeout: 0, closeBtn: "Close", multiLine: true, message: "HEMP links broken: " + count,
                    caption: items.slice(0, 3).map((item) => item.short).join(" · ") + (items.length > 3 ? " · and " + (items.length - 3) + " more" : ""),
                    actions: items.length ? [{ label: "Show", color: "white", handler: () => this.showBrokenHempLinks(items) }] : [] });
            },
            // the References panel lists them, under the first one's file opened at its line in its own root (the panel is the
            // editor's); each item opens in its root, as a reference does
            showBrokenHempLinks(items) {
                const first = items.find((item) => item.rootId && item.relativePath);
                if (first) this.openArtifact(first);
                this.refs = { title: "HEMP links the pull broke", items, loading: false };
            },
            mergeUpstream() {
                const upstream = this.status && this.status.upstream;
                if (!upstream) return;
                this.post("mergeBranch", { rootId: this.rootId, branch: upstream, mergeCommit: true }).then((answer) => {
                    if (answer.conflict) { this.note(moqui.l10n.localize("The merge stopped at conflicts"), "warning"); this.afterConflict(); return; }
                    this.note("Merged " + upstream); this.refreshStatus(); this.reloadTabs();
                }, this.fail);
            },
            cancelNetwork() { if (this.progress) this.post("cancelGit", { operationId: this.progress.id }).catch(() => {}); },
            // a push that overwrites the remote branch, for the full tier, after the remote branch is typed back (question 8)
            forcePush() {
                const status = this.status || {};
                const target = status.upstream || ("origin/" + (status.branch || ""));
                this.$q.dialog({ title: "Force push", message: "This overwrites " + target + " with your branch, as long as it still has what you last fetched. Type " +
                    target + " to confirm.", prompt: { model: "", type: "text" }, cancel: true, ok: { label: "Force push", color: "negative" } })
                    .onOk((typed) => this.network("push", { forceWithLease: true, confirmRef: typed }).catch(() => {}));
            },
            // Push; on a hosted repository a branch other than its default one may open a merge request after (21.4)
            push() {
                return this.network("push").then((answer) => {
                    const branch = this.status && this.status.branch;
                    if (!answer || !this.hosted || !branch || branch === this.hosted.defaultBranch) return answer;
                    this.$q.notify({ type: "info", timeout: 10000, closeBtn: "Close", message: "Pushed " + branch + ". Open a merge request into " +
                        this.hosted.defaultBranch + "?", actions: [{ label: "Open", color: "white", handler: () => this.openMergeRequest(branch) }] });
                    return answer;
                }, () => null);
            },
            // a branch pushed to a fork's remote (Fork adds it as fork) comes from the fork: the server takes the
            // branch's remote (its pushRemote, else its remote) and resolves its repository (sourceRepositoryId), unless
            // the caller names a remote
            openMergeRequest(branch, remote) {
                return this.ask("Title of the merge request of " + (remote ? remote + "/" : "") + branch, "").then((title) => {
                    if (title === null || title === undefined) return null;
                    const params = { rootId: this.rootId, sourceBranch: branch, title };
                    if (remote) params.sourceRemote = remote;
                    return this.post("openMergeRequest", params).then((answer) => {
                        const made = answer.mergeRequest || {};
                        this.note("Opened merge request !" + made.mergeRequestNum + (made.sourceRepositoryId ? " from " + made.sourceRepositoryId : "") + " into " + made.target);
                        return made;
                    }, this.fail);
                });
            },
            // push to review (Dogfood F5): for a user who may view the hosted repository and not push to it
            propose() {
                const target = (this.hosted && this.hosted.defaultBranch) || "main";
                this.$q.dialog({ title: "Propose your commits for " + target, message: "They go to " + (this.hosted ? this.hosted.repositoryPath : "the server") +
                    " for review as a merge request (refs/for/" + target + "). A title (or leave it for the last commit's):",
                    prompt: { model: "", type: "text" }, cancel: true, ok: { label: "Propose" } }).onOk((title) => {
                    this.busy = "propose";
                    const id = "git-" + Date.now().toString(36);
                    this.progress = { id, what: "propose", line: "" };
                    this.post("propose", { rootId: this.rootId, targetBranch: target, title: title || "", topic: (this.status && this.status.branch) || "",
                        operationId: id }).then((answer) => {
                        this.busy = ""; this.progress = null;
                        this.note("Proposed for " + answer.target + (answer.output ? ": " + answer.output.trim().split("\n").pop() : ""));
                    }, (error) => { this.busy = ""; this.progress = null; this.fail(error); });
                });
            },
            // the activities offered from what changed first (H21): checked ones go in the commit as Activity: trailers
            publish() {
                this.busy = "publish";
                // an offer that fails does not stop Publish: it goes on with none, and says why
                this.get("publishActivities", { rootId: this.rootId }).catch((error) => ({ error: pure.errorText(error) })).then((offer) => {
                    this.busy = "";
                    const choices = pure.publishChoices(offer);
                    const send = (summary, activities) => {
                        this.busy = "publish";
                        this.post("publish", { rootId: this.rootId, summary: summary || "", task: this.commitForm.task, activities: activities.join(",") }).then((answer) => {
                            this.busy = "";
                            this.note(answer.message || "Published", answer.published ? "positive" : "warning");
                            this.refreshStatus();
                        }, this.fail);
                    };
                    this.$q.dialog({ title: "Publish the site's changes", message: "Commit the site component's " + this.siteChanges +
                        " changed files and push them. A summary (or leave it for one that names the files):",
                        prompt: { model: "", type: "text" }, cancel: true, ok: { label: choices.items.length ? "Next" : "Publish" } }).onOk((summary) => {
                        if (!choices.items.length) { if (offer.unmatchedCount || offer.error) this.note(choices.message, "warning"); send(summary, []); return; }
                        this.$q.dialog({ title: "Activities delivered", message: choices.message,
                            options: { type: "checkbox", model: choices.model, items: choices.items }, cancel: true, ok: { label: "Publish" } })
                            .onOk((activities) => send(summary, activities || []));
                    });
                }, this.fail);
            },
            switchBranch(name) {
                this.post("switchBranch", { rootId: this.rootId, branch: name }).then(() => {
                    this.note("On " + name); this.refreshStatus(); this.treeKey++; this.tabs.forEach((tab) => this.reloadTab(tab));
                }, this.fail);
            },
            newBranch(from) {
                return this.ask(from ? "New branch at " + String(from).slice(0, 9) : "New branch from the current one", "").then((name) => {
                    if (!name) return null;
                    const params = { rootId: this.rootId, branch: name };
                    if (from) params.startPoint = from;
                    return this.post("createBranch", params).then(() => { this.note("On " + name); this.refreshStatus(); this.reloadTabs(); }, this.fail);
                });
            },
            // the Commits tab, a page at a time, for the branch or one path (History)
            loadLog(more) {
                const page = more ? this.logPage + 1 : 0;
                const params = { rootId: this.rootId, pageSize: 100, pageIndex: page };
                if (this.logPath) params.path = this.logPath;
                return this.get("log", params).then((answer) => {
                    const commits = answer.commits || [];
                    this.log = more ? this.log.concat(commits) : commits;
                    this.logPage = page; this.logMore = commits.length === 100;
                    this.commitStates(commits.slice(0, 50).map((commit) => commit.id)).then((states) => { this.logStates = Object.assign({}, more ? this.logStates : {}, states); });
                }, this.fail);
            },
            history(path) { this.logPath = path || ""; this.commitDetail = null; this.diff = null; this.tab = "commits"; this.loadLog(); },
            // ---- a group server's review, checks and agreement (21.4, 21.5, 21.7) ----
            // the combined check state of each commit, on a hosted repository: { id: failure | pending | success }
            commitStates(ids) {
                const wanted = (ids || []).filter((id) => id);
                if (!this.hosted || !wanted.length) return Promise.resolve({});
                return this.get("commitStates", { rootId: this.rootId, commitIds: wanted.join(",") }).then((answer) => answer.states || {}, () => ({}));
            },
            stateColor(state) { return state === "failure" ? "negative" : state === "pending" ? "warning" : state === "success" ? "positive" : "grey"; },
            openChecks(commitId) { if (commitId) this.loadGit().then(() => { this.checksCommit = commitId; }); },
            // the open threads of the merge request whose branch is checked out, on this file: marks in the gutter
            loadThreads(tab) {
                if (!this.hosted || !tab || tab.binary) return;
                this.get("fileThreads", { rootId: this.rootId, path: tab.path }).then((answer) => { tab.threads = answer.threads || []; }, () => { tab.threads = []; });
            },
            threadMarks(tab) {
                const threads = (tab && tab.threads) || [];
                if (!threads.length) return null;
                return threads.map((thread) => {
                    const first = (thread.comments || [])[0] || {};
                    return { from: thread.newLine, to: thread.newLine, commit: "thread", author: first.author || "", time: 0,
                        summary: (thread.comments || []).map((comment) => (comment.author || "") + ": " + (comment.body || "")).join("\n") };
                });
            },
            // whether the next commit's author has signed the hosted repository's agreement, as the server reports it
            loadAgreement() {
                if (!this.hosted) { this.agreement = null; return; }
                const rootId = this.rootId;
                this.get("agreement", { rootId }).then((answer) => { if (this.rootId === rootId) this.agreement = Object.assign({ rootId }, answer); }, () => {});
            },
            // Sign: your line under both lists of AUTHORS.md, committed alone, by you (an agent has no tool for it)
            signAgreement() {
                const agreement = this.agreement || {};
                this.$q.dialog({ title: "Sign the contributor agreement", message: moqui.l10n.localize("Your line goes under both lists of AUTHORS.md, as \"${line}\", and is committed alone. Your legal name:")
                    .split("${line}").join(agreement.line || "- Written in <year> by <legal name> - <account>"),
                    prompt: { model: "", type: "text" }, cancel: true }).onOk((legalName) => {
                    if (!legalName) return;
                    this.post("signAgreement", { rootId: this.rootId, legalName }).then((answer) => {
                        this.note("Signed: " + answer.line + ". Push it to the server."); this.agreement = Object.assign({}, this.agreement, { signedHere: true });
                        this.refreshStatus(); this.loadLog();
                    }, this.fail);
                });
            },
            replay(kind) {
                const commit = this.commitDetail;
                if (!commit) return;
                const verb = kind === "revert" ? "Revert" : "Cherry-pick";
                this.$q.dialog({ title: verb + " " + String(commit.id).slice(0, 9) + "?", message: (commit.message || "").split("\n")[0], cancel: true })
                    .onOk(() => this.post(kind === "revert" ? "revertCommit" : "cherryPick", { rootId: this.rootId, commitId: commit.id }).then((answer) => {
                        if (answer.conflict) { this.note(verb + " stopped at conflicts", "warning"); this.afterConflict(); return; }
                        this.note(verb + " done"); this.refreshStatus(); this.loadLog(); this.reloadTabs();
                    }, this.fail));
            },
            tagHere() {
                const commit = this.commitDetail;
                if (commit) this.ask("Tag " + String(commit.id).slice(0, 9), "").then((tag) => {
                    if (tag) this.post("createTag", { rootId: this.rootId, tag, commitId: commit.id }).then(() => this.note("Tagged " + tag), this.fail);
                });
            },
            copyId() { const commit = this.commitDetail; if (commit && root.navigator && root.navigator.clipboard) root.navigator.clipboard.writeText(commit.id).then(() => this.note("Copied")); },
            // Browse files at this commit: its tree a directory at a time, a file read only
            browseTree(path) {
                const commit = this.commitDetail;
                if (!commit) return;
                this.get("tree", { rootId: this.rootId, rev: commit.id, path: path || "" }).then((answer) => {
                    this.tree = { path: path || "", entries: answer.entries || [], file: null };
                }, this.fail);
            },
            browseFile(entry) {
                const commit = this.commitDetail;
                if (entry.dir) { this.browseTree(entry.path); return; }
                this.get("fileAt", { rootId: this.rootId, rev: commit.id, path: entry.path }).then((answer) => {
                    this.tree.file = { path: entry.path, text: answer.binary ? "(a binary file)" : answer.text || "" };
                }, this.fail);
            },
            // Blame on the current tab: who last changed each run of its lines, in the editor's gutter
            toggleBlame() {
                const tab = this.current;
                if (!tab) return;
                if (tab.blame) { tab.blame = null; return; }
                this.get("blame", { rootId: this.rootId, path: tab.path }).then((answer) => {
                    tab.blame = answer.ranges || [];
                    if (!tab.blame.length) this.note(moqui.l10n.localize("Not committed yet: no blame"), "info");
                }, this.fail);
            },
            stageCurrent() { const tab = this.current; if (tab) this.stage([{ path: tab.path }]); },
            discardCurrent() { const tab = this.current; if (tab) this.discard([{ path: tab.path }]); },
            diffCurrent() { const tab = this.current; if (tab) { this.tab = "changes"; this.showDiff({ path: tab.path }, false); } },
            openCommit(commit) {
                this.get("commitInfo", { rootId: this.rootId, commitId: commit.id }).then((answer) => {
                    this.commitDetail = Object.assign({ id: commit.id }, answer); this.diff = null; this.tree = null;
                }, this.fail);
            },
            commitDiff(file) {
                this.get("diff", { rootId: this.rootId, path: file.path, commitId: this.commitDetail.id }).then((answer) => {
                    this.diff = { path: file.path, original: answer.original || "", modified: answer.modified || "" };
                }, this.fail);
            },
            // 6.5: offered where the runtime has moq; the session is followed until it ends, then Restart runs the build
            rebuildNote() { return pure.rebuildNote(this.rebuild); },
            rebuildOffered() { return pure.rebuildOffered(this.rebuild); },
            needRebuild() {
                if (this.rebuild.needed) return;
                this.rebuild.needed = true;
                this.get("rebuildStatus", {}).then((answer) => { this.rebuild.available = !!answer.available; }, () => {});
            },
            rebuildNow() {
                this.$q.dialog({ title: moqui.l10n.localize("Rebuild?"), message: "./moq build runs in a terminal on this machine; restart once it succeeds.", cancel: true })
                    .onOk(() => this.post("rebuild").then((answer) => {
                        if (!answer.sessionId) return;
                        Object.assign(this.rebuild, { sessionId: answer.sessionId, state: "running", exitStatus: null });
                        const terminal = moqui.terminal;
                        if (terminal && terminal.refresh && terminal.showSomewhere) terminal.refresh().then(() => terminal.showSomewhere(answer.sessionId));
                        clearInterval(this.rebuildTimer);
                        this.rebuildTimer = setInterval(() => this.get("rebuildStatus", { sessionId: this.rebuild.sessionId }).then((status) => {
                            if (status.state === "running") return;
                            clearInterval(this.rebuildTimer);
                            Object.assign(this.rebuild, { state: status.state, exitStatus: status.exitStatus });
                        }, () => clearInterval(this.rebuildTimer)), 3000);
                    }, this.fail));
            },
            restart() {
                this.$q.dialog({ title: moqui.l10n.localize("Restart the server?"), message: "Sessions and the sim overlay are lost; the open tabs come back.", cancel: true })
                    .onOk(() => this.post("restart").then(() => { this.note(moqui.l10n.localize("Restarting…"), "warning"); this.restartNeeded = false; }, this.fail));
            },
            isDirtyAll(tab) { return pure.isDirtyAll(tab); },
            trailerOf(key) { return pure.trailerOf(key); },
            // The user's editor settings (DEV_AIDE_EDITOR) to the editors of this page, as long as it is here: an app page
            // opened after it in the same window has CodeMirror's (setSettings(null) as the Workspace goes).
            loadEditorSettings() {
                const apply = (settings) => {
                    if (this.unmounted) return;
                    if (!this.holdsSettings) { this.holdsSettings = true; devAide.settingsHolders = (devAide.settingsHolders || 0) + 1; }
                    // Save's keys are the shell action's (devSave), in the text editor too
                    const save = this.saveKeys();
                    if (save) settings.keys = Object.assign({}, settings.keys, { save });
                    this.setEditorSettings(settings);
                };
                return this.get("editorSettings").then((answer) => {
                    // the TypeScript check of a script (5.4) is the Workspace's: the editor takes its problems as lint
                    this.typeCheck = !!(answer && answer.settings && answer.settings.typeCheck);
                    apply(pure.editorSettingsOf(answer));
                }, () => apply({ keys: {} }));
            },
            setEditorSettings(settings) {
                const codeEditor = moqui.codeEditor || (moqui.codeEditor = {});
                if (codeEditor.setSettings) codeEditor.setSettings(settings);
                else codeEditor.settings = settings;
            },
            // The Workspace's own commands as key map actions, while it is on the page.
            registerKeys() {
                const keymap = moqui.keymap;
                if (!keymap || !keymap.registerScope) return null;
                this.keyBindings = pure.WORKSPACE_KEYS.map((command) => ({ keys: command.keys, action: command.action,
                    label: moqui.l10n.localize(command.label), run: () => { this[command.run](); return true; } }));
                return keymap.registerScope("dev-aide", this.keyBindings);
            },
            // devSave's keys as the KEYMAP preference makes them, in CodeMirror's form; null with no shell key map
            saveKeys() {
                const keymap = moqui.keymap;
                const binding = (this.keyBindings || []).find((item) => item.action === "devSave");
                return keymap && keymap.keysOf && binding ? pure.codeMirrorKeys(keymap.keysOf("dev-aide", binding)) || null : null;
            },
            showSearch() { this.tab = "code"; this.rail = "search"; },
            saveCurrent() { if (this.current) this.save(this.current); },
            // Mod+Z and Mod+Shift+Z in a visual view: the buffer's undo and redo (Save is the key map's devSave)
            onViewKey(event, tab) {
                const mod = event.ctrlKey || event.metaKey;
                if (!mod) return;
                const target = event.target;
                // a field of the view keeps its own undo
                if (target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable)) return;
                const key = event.key.toLowerCase();
                if (key === "z") { event.preventDefault(); if (event.shiftKey) this.redo(tab); else this.undo(tab); }
                else if (key === "y") { event.preventDefault(); this.redo(tab); }
            }
        },
        template: `
<div class="m-dev-workspace column no-wrap" :class="{ 'm-dev-guided': guided }" id="DevWorkspace" tabindex="-1">
  <div v-if="guided" class="row items-center no-wrap q-gutter-x-sm q-px-sm q-py-xs" id="DevGuidedBar">
    <q-icon :name="root && root.upstream ? 'sym_o_lock' : 'sym_o_folder'" size="18px"><q-tooltip v-if="root && root.upstream" max-width="24rem">{{upstreamHint}}</q-tooltip></q-icon>
    <span class="text-subtitle2 ellipsis">{{current ? current.path.split('/').pop() : ''}}</span>
    <span class="text-caption m-muted ellipsis">{{root ? root.label : ''}}</span>
    <q-space></q-space>
    <q-btn dense flat no-caps icon="sym_o_code" label="Open in Workspace" :href="workspaceLink" type="a" id="DevOpenInWorkspace"></q-btn>
  </div>
  <div v-else class="m-dev-repo-bar row items-center q-gutter-x-sm q-px-sm q-py-xs">
    <q-select dense outlined emit-value map-options options-dense style="min-width: 14rem" :model-value="rootId" @update:model-value="selectRoot"
        :options="roots.map(r => ({ label: r.label + (r.upstream ? '' : ' (site)'), value: r.id, upstream: r.upstream }))" id="DevRootSelect">
      <template v-slot:prepend><q-icon :name="root && root.upstream ? 'sym_o_lock' : 'sym_o_folder'" size="18px"><q-tooltip v-if="root && root.upstream" max-width="24rem">{{upstreamHint}}</q-tooltip></q-icon></template>
    </q-select>
    <q-chip v-if="root && root.upstream" dense square clickable icon="sym_o_lock" class="m-dev-upstream-chip" id="DevUpstreamChip"
        @click="openSettings">upstream{{upstreamEdits ? ' · editing on' : ''}}<q-tooltip max-width="24rem">{{upstreamHint}}</q-tooltip></q-chip>
    <template v-if="isGit && status">
      <q-btn-dropdown dense flat no-caps icon="sym_o_account_tree" :label="status.branch || 'detached'" id="DevBranchMenu">
        <q-list dense style="min-width: 12rem">
          <q-item v-for="branch in status.branches" :key="branch.name" clickable v-close-popup @click="switchBranch(branch.name)" :active="branch.current">
            <q-item-section>{{branch.name}}</q-item-section><q-item-section side v-if="branch.upstream" class="text-caption">{{branch.upstream}}</q-item-section>
          </q-item>
          <q-separator></q-separator>
          <q-item clickable v-close-popup @click="newBranch()"><q-item-section>New branch…</q-item-section></q-item>
          <q-item v-if="advanced && tier === 'full' && status.upstream" clickable v-close-popup @click="forcePush"><q-item-section class="text-negative">Force push…</q-item-section></q-item>
        </q-list>
      </q-btn-dropdown>
      <span class="text-caption m-muted" v-if="status.upstream">↑{{status.ahead}} ↓{{status.behind}}</span>
      <span class="text-caption" id="DevChangeCount">{{changeCount}} changed</span>
    </template>
    <span v-else-if="isGit" class="text-caption m-muted" role="status">Loading repository status…</span>
    <q-chip v-else-if="root && root.kind === 'hosted'" dense square icon="sym_o_cloud" id="DevHostedChip">{{root.hostedBranch.repositoryId}} · {{root.hostedBranch.branch}} · no working tree</q-chip>
    <q-chip v-else-if="root" dense square icon="sym_o_folder_off" id="DevNotGit">{{root.label}} · {{root.kind === 'git' ? 'Git is unavailable' : 'Not a git repository'}}</q-chip>
    <q-chip v-if="hostedInfo && !hostedInfo.canCommit" dense square icon="sym_o_lock" color="orange-3" id="DevHostedRefusal">Saves refused<q-tooltip max-width="24rem">{{hostedInfo.refusal}}</q-tooltip></q-chip>
    <q-space></q-space>
    <q-btn dense flat no-caps label="Fetch" :disable="!isGit || !canWrite" :loading="busy === 'fetch'" @click="network('fetch')"><q-tooltip v-if="!isGit">Not a git repository</q-tooltip></q-btn>
    <q-btn dense flat no-caps label="Pull" :disable="!isGit || !canWrite" :loading="busy === 'pull'" @click="network('pull')"></q-btn>
    <q-btn v-if="mayPush" dense flat no-caps :label="'Push' + (status && status.ahead ? ' ' + status.ahead : '')" :disable="!isGit || !canWrite || (root && root.publishBranchRequired)" :loading="busy === 'push'" @click="push()"></q-btn>
    <q-btn v-else dense flat no-caps label="Propose" :disable="!isGit || !canWrite" :loading="busy === 'propose'" @click="propose()" id="DevPropose">
      <q-tooltip>You may not push to {{hosted.repositoryPath}}: your commits go to the server for review as a merge request</q-tooltip></q-btn>
    <q-btn dense flat no-caps label="Commit…" :disable="!isGit || !canWrite" @click="tab = 'changes'"></q-btn>
    <span><q-btn dense unelevated no-caps color="primary" :label="'Publish' + (siteChanges ? ' ' + siteChanges : '')" :disable="!isGit || !canWrite || !siteChanges" :loading="busy === 'publish'" @click="publish" id="DevPublish"></q-btn>
      <q-tooltip v-if="tier === 'view' && siteChanges">Publishing needs the extend tier of Dev AIDE; you have view</q-tooltip></span>
  </div>
  <q-banner v-if="root && root.worktreeOf" dense class="bg-blue-1 text-black" id="DevWorktreeBanner">A worktree of {{(roots.find((item) => item.id === root.worktreeOf) || {}).label || root.worktreeOf}}
    for an Assist session: not loaded, so the server keeps running the main tree. Check and commit here, and Dev Assist runs its specs on it; a session that needs to see its changes live works in the main tree.</q-banner>
  <q-banner v-if="root && root.kind === 'hosted'" dense class="bg-blue-1 text-black" id="DevHostedBanner">{{root.hostedBranch.repositoryId}} at {{root.hostedBranch.branch}}, hosted on this server:
    not loaded or run. Each Save is a commit to {{root.hostedBranch.branch}} as you{{hostedInfo && hostedInfo.refusal ? '; ' + hostedInfo.refusal : ''}}.</q-banner>
  <q-banner v-if="restartNeeded" dense class="bg-amber-2 text-black" id="DevRestartBanner">{{ t('A change needs a restart to apply') }}.
    <span v-if="rebuildNote()"> {{ rebuildNote() }}</span>
    <template v-slot:action><q-btn v-if="rebuildOffered()" dense flat no-caps label="Rebuild" @click="rebuildNow" id="DevRebuild"></q-btn><q-btn v-if="rebuild.state !== 'running'" dense flat no-caps label="Restart" @click="restart"></q-btn><q-btn dense flat no-caps label="Later" @click="restartNeeded = false"></q-btn></template>
  </q-banner>
  <q-tabs v-if="!guided" dense align="left" no-caps v-model="tab" class="m-dev-tabs">
    <q-tab name="code" label="Code"></q-tab>
    <q-tab name="changes" :label="'Changes' + (changeCount ? ' ' + changeCount : '')" :disable="!isGit"></q-tab>
    <q-tab name="commits" label="Commits" :disable="!isGit" @click="loadLog()"></q-tab>
    <q-tab v-if="advanced" name="branches" label="Branches" :disable="!isGit" id="DevBranchesTab"></q-tab>
    <q-tab v-if="advanced" name="tags" label="Tags" :disable="!isGit"></q-tab>
    <q-tab v-if="advanced" name="stashes" label="Stashes" :disable="!isGit"></q-tab>
    <q-tab v-if="hosted" name="mergeRequests" label="Merge requests" :disable="!isGit" id="DevMergeRequestsTab"></q-tab>
    <q-tab name="sessions" label="Sessions" :disable="!isGit" id="DevSessionsTab"></q-tab>
    <q-tab name="settings" label="Settings" :disable="!isGit"></q-tab>
    <q-tab v-if="review" name="review" :label="'Review ' + review.files.length" id="DevReviewTab"></q-tab>
    <q-space></q-space>
    <q-toggle dense size="xs" v-model="advanced" label="Advanced" class="q-mr-sm text-caption" id="DevAdvanced"></q-toggle>
  </q-tabs>
  <div v-if="progress" class="row items-center no-wrap q-px-sm q-gutter-x-sm text-caption" id="DevGitProgress">
    <q-spinner size="1em"></q-spinner><span class="ellipsis">{{progress.what}}: {{progress.line || 'starting…'}}</span><q-space></q-space>
    <q-btn dense flat no-caps size="sm" label="Cancel" @click="cancelNetwork"></q-btn>
  </div>
  <div v-if="status && status.operation" class="row items-center no-wrap q-px-sm text-caption bg-orange-2 text-black" id="DevOperationBanner">
    A {{status.operation}} stopped at conflicts: resolve each file in Changes, then commit.
    <q-space></q-space><q-btn dense flat no-caps size="sm" label="Open the conflicts" @click="afterConflict"></q-btn>
  </div>
  <template v-if="gitLoaded && isGit && status">
    <m-dev-git-branches v-if="tab === 'branches'" :ws="this" :key="'b' + rootId"></m-dev-git-branches>
    <m-dev-git-tags v-if="tab === 'tags'" :ws="this" :key="'t' + rootId"></m-dev-git-tags>
    <m-dev-git-stashes v-if="tab === 'stashes'" :ws="this" :key="'s' + rootId"></m-dev-git-stashes>
    <m-dev-git-settings v-if="tab === 'settings'" :ws="this" :key="'g' + rootId"></m-dev-git-settings>
    <m-dev-git-merge-requests v-if="tab === 'mergeRequests' && hosted" :ws="this" :key="'m' + rootId"></m-dev-git-merge-requests>
    <m-dev-git-sessions v-if="tab === 'sessions'" :ws="this" :key="'w' + rootId"></m-dev-git-sessions>
  </template>
  <q-separator></q-separator>
  <div class="col row no-wrap m-dev-body" ref="code" v-show="tab === 'code'" :class="{'m-dev-stack': !guided && treeLayout.stacked}">
    <div class="m-dev-side column no-wrap relative-position" v-if="!guided" :style="treeLayout.stacked ? null : {width: treeLayout.width + 'px'}">
      <div v-if="!treeLayout.stacked" class="m-drawer-resize" :class="{'m-drawer-resize-active': treeDragging}"
          role="separator" aria-orientation="vertical" tabindex="0" :aria-label="t('File tree width')"
          :aria-valuemin="treeLayout.min" :aria-valuemax="treeLayout.max" :aria-valuenow="treeLayout.width"
          @pointerdown="treeStart" @keydown="treeAdjust" @dblclick="treeSave(0)"></div>
      <div class="row items-center q-px-xs" ref="railHead">
        <q-btn-toggle dense flat no-caps v-model="rail" :options="[{ label: 'Files', value: 'files' }, { label: 'Search', value: 'search' }, { label: 'Tasks', value: 'tasks' }, { label: 'Reloads', value: 'reloads' }]"
            @update:model-value="$event === 'tasks' && loadTasks(); $event === 'reloads' && loadReloads()" id="DevRail"></q-btn-toggle>
        <div class="row q-ml-auto">
          <q-btn dense flat round icon="sym_o_note_add" aria-label="New file" :disable="!canWrite" @click="newFile(null)"><q-tooltip>New file</q-tooltip></q-btn>
          <q-btn dense flat round icon="sym_o_create_new_folder" aria-label="New folder" :disable="!canWrite" @click="newFolder(null)"><q-tooltip>New folder</q-tooltip></q-btn>
          <q-btn v-if="tier === 'full'" dense flat round icon="sym_o_extension" :aria-label="t('New component')" @click="newComponent" id="DevNewComponent"><q-tooltip>{{ t('New component') }}</q-tooltip></q-btn>
          <q-btn dense flat round icon="sym_o_search" :aria-label="t('Go to file')" @click="openGoto"><q-tooltip>Go to file (Ctrl+P)</q-tooltip></q-btn>
          <q-btn dense flat round icon="sym_o_data_object" aria-label="Go to artifact" @click="openArtifactGoto" id="DevGotoArtifact"><q-tooltip>Go to artifact (Ctrl+Shift+O)</q-tooltip></q-btn>
        </div>
      </div>
      <div v-show="rail === 'files'" class="col scroll">
        <m-file-tree v-if="rootId" :key="rootId" :load="loadDir" :reload-key="treeKey" v-model:selected="selected" @open="openFile" @menu="treeMenu"></m-file-tree>
        <q-menu ref="treeMenu" context-menu touch-position>
          <q-list dense style="min-width: 10rem">
            <q-item clickable v-close-popup :disable="!canWrite" @click="newFile(menuTarget)"><q-item-section>New file</q-item-section></q-item>
            <q-item clickable v-close-popup :disable="!canWrite" @click="newFolder(menuTarget)"><q-item-section>New folder</q-item-section></q-item>
            <q-item clickable v-close-popup :disable="!canWrite" @click="renamePath(menuTarget)"><q-item-section>Rename or move</q-item-section></q-item>
            <q-item clickable v-close-popup :disable="!canWrite" @click="deletePath(menuTarget)"><q-item-section>Delete</q-item-section></q-item>
            <q-item clickable v-close-popup @click="copyPath(menuTarget)"><q-item-section>Copy path</q-item-section></q-item>
            <q-item v-if="isGit" clickable v-close-popup @click="history(menuTarget && menuTarget.path)"><q-item-section>History</q-item-section></q-item>
          </q-list>
        </q-menu>
      </div>
      <div v-show="rail === 'search'" class="col column no-wrap q-pa-xs">
        <q-input dense outlined v-model="search.query" :placeholder="t('Search in files')" @keyup.enter="runSearch" id="DevSearchQuery"></q-input>
        <div class="row items-center no-wrap">
          <q-checkbox dense size="xs" v-model="search.regex" label=".*"></q-checkbox>
          <q-checkbox dense size="xs" v-model="search.caseSensitive" label="Aa" class="q-ml-sm"></q-checkbox>
          <q-input dense borderless v-model="search.pathFilter" placeholder="in path" class="q-ml-sm col"></q-input>
          <q-btn v-if="canWrite && !(root && root.kind === 'hosted')" dense flat round size="sm" icon="sym_o_find_replace" :color="replace.open ? 'primary' : undefined" :aria-label="t('Replace')"
              @click="replace.open = !replace.open; replace.preview = null" id="DevReplaceToggle"><q-tooltip>{{ t('Replace across files') }}</q-tooltip></q-btn>
        </div>
        <div v-if="replace.open && canWrite" class="row items-center no-wrap q-gutter-x-xs" id="DevReplace">
          <q-input dense outlined class="col" v-model="replace.text" :placeholder="t('Replace with')" @keyup.enter="previewReplace" id="DevReplaceText"></q-input>
          <q-btn dense flat no-caps size="sm" :label="t('Preview')" :disable="!search.query" :loading="replace.running && !replace.preview" @click="previewReplace" id="DevReplacePreview"></q-btn>
          <q-btn dense unelevated no-caps size="sm" color="primary" :label="t('Replace')" :disable="!replace.preview" :loading="replace.running && !!replace.preview"
              @click="applyReplace" id="DevReplaceApply"></q-btn>
        </div>
        <div v-if="replace.result" class="text-caption q-pa-xs" id="DevReplaceResult">
          <div>{{ replace.result.replaced.reduce((sum, done) => sum + done.count, 0) }} replaced in {{ replace.result.replaced.length }} files</div>
          <div v-for="item in replace.result.refused" :key="item.path" class="text-warning">{{item.path}}: {{item.reason}}</div>
        </div>
        <q-linear-progress v-if="search.running" indeterminate></q-linear-progress>
        <q-list v-if="replace.open && replace.preview" dense class="col scroll" id="DevReplaceFiles">
          <q-item-label v-if="!replace.preview.files.length" caption class="q-pa-sm">{{ t('No matches') }}</q-item-label>
          <template v-for="file in replace.preview.files" :key="file.path">
            <q-item dense :data-path="file.path">
              <q-item-section side><q-checkbox dense size="xs" :disable="!!file.refused" :model-value="file.matches.every(hit => hit.chosen)"
                  @update:model-value="v => chooseFile(file, v)"></q-checkbox></q-item-section>
              <q-item-section><q-item-label caption class="ellipsis">{{file.path}} · {{file.matches.length}}{{file.more ? '+' : ''}}</q-item-label>
                <q-item-label v-if="file.refused" caption class="text-warning">{{file.refused}}</q-item-label></q-item-section>
            </q-item>
            <q-item v-for="hit in file.matches" :key="file.path + ':' + hit.index" dense clickable class="q-pl-lg" @click="openFile(file.path, hit.line)">
              <q-item-section side><q-checkbox dense size="xs" :disable="!!file.refused" v-model="hit.chosen" @click.stop></q-checkbox></q-item-section>
              <q-item-section><q-item-label caption class="ellipsis m-dev-mono">{{hit.line}}: {{hit.text}}</q-item-label>
                <q-item-label class="ellipsis m-dev-mono">{{hit.after}}</q-item-label></q-item-section>
            </q-item>
          </template>
          <q-item v-if="replace.preview.truncated"><q-item-section class="text-caption">{{ t('The first files and matches only') }}</q-item-section></q-item>
        </q-list>
        <q-list v-else dense class="col scroll" id="DevSearchResults">
          <q-item v-for="(hit, index) in search.results" :key="index" clickable @click="openFile(hit.path, hit.line)">
            <q-item-section><q-item-label caption>{{hit.path}}:{{hit.line}}</q-item-label><q-item-label class="ellipsis m-dev-mono">{{hit.text}}</q-item-label></q-item-section>
          </q-item>
          <q-item v-if="search.truncated"><q-item-section class="text-caption">The first 500 lines only</q-item-section></q-item>
        </q-list>
      </div>
      <div v-show="rail === 'tasks'" class="col column no-wrap q-pa-xs" id="DevTasks">
        <template v-if="taskList.repositoryPath || taskList.issuesError">
        <div class="row items-center no-wrap text-caption" id="DevIssuesHeader"><span class="ellipsis">{{taskList.issuesError ? 'Issues: ' + taskList.issuesError : 'Open issues · ' + taskList.repositoryPath}}</span>
          <q-space></q-space><q-btn v-if="taskList.repositoryPath" dense flat round size="xs" icon="add" aria-label="New issue" :disable="!isGit" @click="createIssue" id="DevNewIssue">
            <q-tooltip>New issue in {{taskList.repositoryPath}}</q-tooltip></q-btn></div>
        <q-list dense class="scroll" style="max-height: 40%" id="DevIssues">
          <q-item v-for="issue in taskList.issues" :key="'issue-' + issue.taskId" :data-issue="issue.key">
            <q-item-section><q-item-label class="ellipsis">{{issue.title}}</q-item-label>
              <q-item-label caption>{{issue.key}}{{issue.number ? ' · ' + issue.taskId : ''}} · {{issue.statusId}}{{issue.projectName ? ' · ' + issue.projectName : ''}}
                <q-icon v-if="status && status.currentTask === issue.key" name="sym_o_star" size="xs"></q-icon></q-item-label></q-item-section>
            <q-item-section side><q-btn dense flat round size="xs" icon="more_vert" :aria-label="'Actions for ' + issue.key"><q-menu><q-list dense style="min-width: 10rem">
              <q-item v-if="issue.url" clickable v-close-popup :href="issue.url" target="_blank" rel="noopener noreferrer" tag="a"><q-item-section>Open</q-item-section></q-item>
              <q-item clickable v-close-popup @click="copyText(issue.key)"><q-item-section>Copy key</q-item-section></q-item>
              <q-item clickable v-close-popup :disable="!isGit" @click="useTask(issue)"><q-item-section>Use in commit ({{trailerOf(issue.key)}})</q-item-section></q-item>
              <q-item clickable v-close-popup :disable="!isGit" @click="useTask(issue, true)"><q-item-section>{{ t('Set current') }}</q-item-section></q-item>
              <q-item clickable v-close-popup :disable="!isGit || !canWrite" @click="taskBranch(issue)"><q-item-section>Branch</q-item-section></q-item>
            </q-list></q-menu></q-btn></q-item-section>
          </q-item>
          <q-item v-if="!taskList.loading && !taskList.issues.length && !taskList.issuesError"><q-item-section class="text-caption m-muted">No open issues.</q-item-section></q-item>
        </q-list>
        <q-separator class="q-my-xs"></q-separator>
        </template>
        <div class="row items-center no-wrap text-caption"><span class="ellipsis">{{taskList.error ? taskList.sourceLabel + ': ' + taskList.error : 'My tasks · ' + (taskList.sourceLabel || '')}}</span>
          <q-space></q-space><q-btn dense flat round size="xs" icon="refresh" aria-label="Refresh tasks" @click="loadTasks"><q-tooltip>Refresh tasks</q-tooltip></q-btn>
          <q-btn dense flat round size="xs" icon="sym_o_settings" href="/qapps/dev/Tasks" type="a" aria-label="Task source and app"><q-tooltip>Task source and app</q-tooltip></q-btn></div>
        <q-linear-progress v-if="taskList.loading" indeterminate></q-linear-progress>
        <q-list dense class="col scroll">
          <q-item v-for="task in taskList.tasks" :key="task.taskId" :data-task="task.taskId">
            <q-item-section><q-item-label class="ellipsis">{{task.title}}</q-item-label>
              <q-item-label caption>{{task.key}} · {{task.statusId}}{{task.projectName ? ' · ' + task.projectName : ''}}
                <q-icon v-if="status && status.currentTask === task.key" name="sym_o_star" size="xs"></q-icon></q-item-label></q-item-section>
            <q-item-section side><q-btn dense flat round size="xs" icon="more_vert" :aria-label="'Actions for ' + task.key"><q-menu><q-list dense style="min-width: 10rem">
              <q-item v-if="task.url" clickable v-close-popup :href="task.url" target="_blank" rel="noopener noreferrer" tag="a"><q-item-section>Open</q-item-section></q-item>
              <q-item clickable v-close-popup @click="copyText(task.key)"><q-item-section>Copy key</q-item-section></q-item>
              <q-item clickable v-close-popup :disable="!isGit" @click="useTask(task)"><q-item-section>Use in commit</q-item-section></q-item>
              <q-item clickable v-close-popup :disable="!isGit" @click="useTask(task, true)"><q-item-section>{{ t('Set current') }}</q-item-section></q-item>
              <q-item clickable v-close-popup :disable="!isGit || !canWrite" @click="taskBranch(task)"><q-item-section>Branch</q-item-section></q-item>
            </q-list></q-menu></q-btn></q-item-section>
          </q-item>
          <q-item v-if="!taskList.loading && !taskList.tasks.length && !taskList.error"><q-item-section class="text-caption m-muted">No open tasks.</q-item-section></q-item>
        </q-list>
      </div>
      <div v-show="rail === 'reloads'" class="col column no-wrap q-pa-xs" id="DevReloads">
        <div class="row items-center no-wrap text-caption"><span class="ellipsis">{{reloadLog.error ? 'Reload log: ' + reloadLog.error : 'Reload log'}}</span>
          <q-space></q-space><q-btn dense flat round size="xs" icon="refresh" aria-label="Refresh the reload log" @click="loadReloads"><q-tooltip>Refresh</q-tooltip></q-btn></div>
        <q-linear-progress v-if="reloadLog.loading" indeterminate></q-linear-progress>
        <q-list dense class="col scroll">
          <q-item v-for="(entry, index) in reloadLog.rows" :key="index" :data-reload="entry.path">
            <q-item-section><q-item-label class="ellipsis" :title="entry.path">{{(entry.rootLabel ? entry.rootLabel + ' › ' : '') + (entry.path || '').split('/').slice(-3).join('/')}}</q-item-label>
              <q-item-label caption>{{new Date(entry.at).toLocaleTimeString()}} · {{entry.summary}}</q-item-label>
              <q-item-label v-if="entry.problems" caption class="text-warning">{{entry.problems}} {{entry.problems === 1 ? 'problem' : 'problems'}}: {{entry.problem}}</q-item-label></q-item-section>
          </q-item>
          <q-item v-if="!reloadLog.loading && !reloadLog.rows.length && !reloadLog.error"><q-item-section class="text-caption m-muted">No reloads yet. Saved or externally changed files appear here after they are reloaded.</q-item-section></q-item>
        </q-list>
      </div>
    </div>
    <div class="col column no-wrap m-dev-main">
      <div class="row no-wrap items-center m-dev-editor-tabs" v-if="!guided">
        <div v-for="item in tabs" :key="item.path" class="m-dev-editor-tab row no-wrap items-center" :class="{ active: item.path === active }"
            @click="active = item.path" :title="item.path" :data-path="item.path">
          <span class="ellipsis">{{item.path.split('/').pop()}}</span><span v-if="isDirtyAll(item)" class="m-dev-dirty">●</span>
          <q-icon v-if="editorsOf(item.path).length" name="sym_o_group" size="xs" class="q-ml-xs text-amber-8"><q-tooltip>being edited by {{editorsOf(item.path).join(', ')}}</q-tooltip></q-icon>
          <q-btn dense flat round size="xs" icon="close" :aria-label="'Close ' + item.path.split('/').pop()" @click.stop="closeTab(item.path)"></q-btn>
        </div>
      </div>
      <template v-if="current">
        <div class="m-dev-file-status row no-wrap items-center q-px-sm text-caption" id="DevFileStatus">
          <span class="ellipsis">{{root ? root.label : ''}} › {{current.path}}</span>
          <span v-if="current.status" class="m-file-status q-ml-sm" :class="'m-file-status-' + current.status">{{current.status}}</span>
          <span v-else-if="!isGit" class="q-ml-sm m-muted">Not versioned</span>
          <q-chip v-if="current.readOnly" dense square icon="sym_o_lock" class="q-ml-sm" id="DevReadOnly">{{current.readOnlyReason || 'read only'}}</q-chip>
          <q-chip v-if="current.coedit" dense square icon="sym_o_group_work" class="q-ml-sm" color="teal-2" text-color="black" id="DevCoediting"
              :title="'Shared: ' + current.coedit.state">{{coeditNote(current)}}</q-chip>
          <q-chip v-else-if="editorsOf(current.path).length" dense square icon="sym_o_group" class="q-ml-sm" color="amber-3" text-color="black" id="DevEditedBy">being edited by {{editorsOf(current.path).join(', ')}}</q-chip>
          <q-space></q-space>
          <q-btn-toggle v-if="currentViews.length > 1" dense flat no-caps size="sm" :model-value="current.view" @update:model-value="setView(current, $event)"
              :options="currentViews.map(v => ({ label: v.label, value: v.name }))" id="DevViewToggle"></q-btn-toggle>
          <q-btn v-if="isGit && !guided" dense flat round size="sm" icon="more_vert" id="DevFileMenu" aria-label="File actions"><q-tooltip>File actions</q-tooltip><q-menu><q-list dense style="min-width: 10rem">
            <q-item clickable v-close-popup @click="diffCurrent"><q-item-section>Diff</q-item-section></q-item>
            <q-item clickable v-close-popup @click="history(current.path)"><q-item-section>History</q-item-section></q-item>
            <q-item clickable v-close-popup @click="toggleBlame"><q-item-section>{{current.blame ? 'Hide blame' : 'Blame'}}</q-item-section></q-item>
            <q-item v-if="fileOnServer" clickable v-close-popup tag="a" :href="fileOnServer" target="_blank" rel="noopener noreferrer" id="DevFileOnServer">
              <q-item-section>Open on the server</q-item-section></q-item>
            <q-item clickable v-close-popup :disable="!canWrite" @click="stageCurrent"><q-item-section>Stage</q-item-section></q-item>
            <q-item clickable v-close-popup :disable="!canWrite" @click="discardCurrent"><q-item-section>Discard</q-item-section></q-item>
            <q-item clickable v-close-popup :disable="!canWrite" @click="tab = 'changes'"><q-item-section>Commit…</q-item-section></q-item>
          </q-list></q-menu></q-btn>
          <q-btn dense flat no-caps size="sm" label="Save" icon="sym_o_save" :disable="!isDirtyAll(current) || (current.readOnly && !(current.companions || []).length)" :loading="current.saving" @click="save(current)" id="DevSave"></q-btn>
        </div>
        <q-banner v-if="current.changedOnDisk && !current.conflict" dense class="bg-orange-2 text-black" id="DevChangedOnDisk">Changed on disk
          <template v-slot:action>
            <q-btn dense flat no-caps label="Compare" @click="compareDisk(current)"></q-btn>
            <q-btn dense flat no-caps label="Reload" @click="useDisk(current)"></q-btn>
            <q-btn dense flat no-caps label="Keep mine" @click="current.changedOnDisk = false"></q-btn>
          </template>
        </q-banner>
        <div v-if="current.conflict" class="col column no-wrap" id="DevCompare">
          <q-banner dense class="bg-orange-2 text-black">The file on disk (left) changed since it was opened; your text is on the right.
            <template v-slot:action>
              <q-btn dense flat no-caps :label="t('Save mine over it')" @click="keepMine(current)"></q-btn>
              <q-btn dense flat no-caps :label="t(&quot;Take the disk's&quot;)" @click="takeDisk(current)"></q-btn>
            </template>
          </q-banner>
          <m-diff-view class="col" :original="current.conflict.diskText" :modified="current.text" :file-name="current.path" editable
              @update:modified="current.text = $event"></m-diff-view>
        </div>
        <div v-else-if="current.binary" class="q-pa-md m-muted">A binary file: it opens in the browser, not in the editor.</div>
        <template v-else-if="!current.loading">
          <!-- a visual view of the buffer; Text stays mounted beneath it, so the two share one undo history (5.2) -->
          <div v-if="currentSpec && viewsLoaded[current.view]" class="col column no-wrap m-dev-view" :data-view="current.view"
              @keydown.capture="onViewKey($event, current)">
            <component :is="currentSpec.component" class="col" :ctx="currentContext" :tab="current" :outline="current.outline"
                :key="rootId + ':' + current.path + ':' + current.view"></component>
            <div v-if="current.outlineError" class="text-caption text-negative q-px-sm" id="DevOutlineError">The text does not parse, so the view shows it as it last parsed: {{current.outlineError}}</div>
          </div>
          <m-code-editor v-show="!currentSpec" class="col" :key="rootId + ':' + current.path" v-model="current.text" :file-name="current.path"
              :state-key="rootId + ':' + current.path" :read-only="current.readOnly" :blame="current.blame || threadMarks(current)" :schema="current.schema" :lint="lintOf(current)" height="100%"
              :highlight-lines="current.line ? [current.line] : []" @save="save(current)" @cursor="cursor = $event"
              :extensions="editorExtensions()" :collab="current.collab" @ready="editorView = $event"></m-code-editor>
        </template>
        <div class="m-dev-problems" v-if="refs.title" id="DevReferences">
          <div class="row items-center no-wrap q-px-sm q-pt-xs"><span class="text-caption text-weight-medium">{{refs.title}} {{refs.loading ? '…' : refs.items.length}}</span>
            <q-space></q-space><q-btn v-if="refs.artifactId" dense flat no-caps size="sm" label="Browse" type="a"
                :href="'/qapps/dev/Artifacts/Browse?artifactId=' + encodeURIComponent(refs.artifactId)" id="DevBrowseRefs"></q-btn>
            <q-btn dense flat round size="sm" icon="sym_o_close" aria-label="Close references" @click="refs.title = ''"></q-btn></div>
          <q-list dense>
            <q-item v-for="(item, index) in refs.items" :key="index" clickable @click="openArtifact(item)">
              <q-item-section><q-item-label>{{item.label}}</q-item-label><q-item-label caption>{{item.caption}}</q-item-label></q-item-section>
            </q-item>
          </q-list>
        </div>
        <div class="m-dev-problems" v-if="problems.length" id="DevProblems">
          <div class="text-caption q-px-sm q-pt-xs text-weight-medium">Problems {{problems.length}}</div>
          <q-list dense>
            <q-item v-for="(problem, index) in problems" :key="index" class="m-dev-problem" clickable @click="openProblem(problem)">
              <q-item-section avatar><q-icon size="16px" :name="problem.severity === 'error' ? 'sym_o_error' : 'sym_o_warning'" :color="problem.severity === 'error' ? 'negative' : 'warning'"></q-icon></q-item-section>
              <q-item-section><q-item-label><span v-if="problemPlace(problem).file" class="text-weight-medium">{{problemPlace(problem).file}}:</span>{{problem.line ? problem.line + ':' + problem.column + ' ' : ''}}{{problem.message}}</q-item-label>
                <q-item-label caption>{{problem.rule}}{{problem.skill ? ' · ' + problem.skill : ''}}</q-item-label></q-item-section>
            </q-item>
          </q-list>
        </div>
      </template>
      <div v-else class="col flex flex-center m-muted q-pa-md">Open a file from the tree, or Ctrl+P to go to one.</div>
      <div class="m-dev-status-bar row no-wrap items-center q-px-sm text-caption" id="DevStatusBar">
        <span v-if="current">Ln {{cursor.line}}, Col {{cursor.column}} · {{current.lineEnding || 'LF'}} · UTF-8</span>
        <span v-if="status && status.branch" class="q-ml-md">⎇ {{status.branch}}</span>
        <span v-if="problems.length" class="q-ml-md">{{problems.length}} problems</span>
        <q-space></q-space><span class="ellipsis" id="DevLastReload">{{lastReload}}</span>
      </div>
    </div>
  </div>
  <div class="col column no-wrap m-dev-body scroll q-pa-sm" v-if="tab === 'review' && review" id="DevReview">
    <div class="row items-center no-wrap q-gutter-x-sm q-mb-sm">
      <div class="text-subtitle2 ellipsis">Review: {{review.summary}}</div><q-space></q-space>
      <q-btn unelevated no-caps dense color="primary" label="Save accepted" :loading="review.saving" :disable="!canWrite" @click="saveReview" id="DevReviewSave"></q-btn>
      <q-btn flat no-caps dense label="Leave review" @click="leaveReview"></q-btn>
    </div>
    <div class="text-caption m-muted q-mb-sm">Accept or reject each change, edit the text as you like, then Save accepted: the files save as any save does, and Assist reads what you did.</div>
    <div v-for="file in review.files" :key="file.file" class="q-mb-md" :data-review-file="file.path">
      <div class="row items-center no-wrap text-caption text-weight-medium q-mb-xs">
        <span class="ellipsis">{{file.rootId}}:{{file.path}}</span><span v-if="file.new" class="q-ml-xs m-muted">(new)</span>
        <span v-if="file.changedOnDisk && !file.conflict" class="q-ml-xs text-warning">changed on disk since the proposal: merged onto it</span>
      </div>
      <div v-if="file.conflict" class="text-negative text-caption">{{file.conflict}}</div>
      <m-diff-view v-else :original="file.diskText || ''" :modified="file.proposedText" :file-name="file.path" unified editable merge-controls
          @update:modified="file.text = $event"></m-diff-view>
    </div>
  </div>
  <div class="col row no-wrap m-dev-body" v-if="tab === 'changes' && status">
    <div class="m-dev-side column no-wrap scroll q-pa-xs" id="DevChanges">
      <template v-for="(entries, group) in groups" :key="group">
        <div v-if="entries.length" class="row items-center no-wrap q-mt-sm">
          <span class="text-caption text-weight-medium text-capitalize">{{group}} {{entries.length}}</span><q-space></q-space>
          <q-btn v-if="group === 'staged'" dense flat no-caps size="sm" label="Unstage all" @click="unstage(entries)"></q-btn>
          <q-btn v-if="group === 'changes' || group === 'untracked'" dense flat no-caps size="sm" label="Stage all" @click="stage(entries)"></q-btn>
        </div>
        <div v-for="entry in entries" :key="group + entry.path" class="row items-center no-wrap m-dev-change" :data-path="entry.path">
          <span class="m-file-status" :class="'m-file-status-' + entry.letter" :title="entry.filtered ? 'Touched. Git runs a filter on it, so whether it is changed shows once it is staged' : null">{{entry.letter}}{{entry.filtered ? "?" : ""}}</span>
          <a class="ellipsis q-ml-xs cursor-pointer" @click="showDiff(entry, group === 'staged')">{{entry.path}}</a><q-space></q-space>
          <q-btn v-if="group === 'staged'" dense flat round size="xs" icon="remove" :aria-label="'Unstage ' + entry.path" @click="unstage([entry])"><q-tooltip>Unstage</q-tooltip></q-btn>
          <q-btn v-else-if="group !== 'conflicts'" dense flat round size="xs" icon="add" :aria-label="'Stage ' + entry.path" @click="stage([entry])"><q-tooltip>Stage</q-tooltip></q-btn>
          <q-btn v-if="group === 'changes' || group === 'untracked'" dense flat round size="xs" icon="undo" :aria-label="'Discard ' + entry.path" @click="discard([entry])"><q-tooltip>Discard</q-tooltip></q-btn>
          <q-btn dense flat round size="xs" icon="sym_o_open_in_new" :aria-label="'Open ' + entry.path" @click="openFile(entry.path)"><q-tooltip>Open</q-tooltip></q-btn>
        </div>
      </template>
      <q-separator class="q-my-sm"></q-separator>
      <div v-if="agreement && agreement.required && !agreement.signed && !agreement.signedHere" class="row items-center no-wrap text-caption text-warning q-mb-xs" id="DevAgreementWarning">
        <span class="col">{{agreement.authorEmail || "The commit's author"}} has not signed {{hosted && hosted.repositoryPath}}'s contributor agreement: the server may not take these commits.</span>
        <q-btn v-if="agreement.hasAuthorsFile" dense flat no-caps size="sm" :label="t('Sign')" :disable="!canWrite" @click="signAgreement" id="DevSignAgreement"></q-btn></div>
      <q-input dense outlined v-model="commitForm.summary" label="Summary" id="DevCommitSummary"></q-input>
      <q-input dense outlined type="textarea" autogrow v-model="commitForm.body" label="Body" class="q-mt-xs"></q-input>
      <div class="row items-center no-wrap q-mt-xs">
        <q-input dense outlined v-model="commitForm.task" label="Task (trailer)" class="col" id="DevCommitTask">
          <template v-slot:prepend><q-icon name="sym_o_task_alt" size="xs"></q-icon></template></q-input>
        <q-btn dense flat no-caps size="sm" :label="status.currentTask && status.currentTask === commitForm.task ? 'Current' : t('Set current')"
            :disable="status.currentTask === (commitForm.task || null)" @click="setCurrentTask" id="DevSetCurrentTask"></q-btn>
      </div>
      <div class="row q-gutter-x-sm"><q-checkbox dense size="xs" v-model="commitForm.amend" label="Amend" @update:model-value="amendChanged"></q-checkbox>
        <q-checkbox dense size="xs" v-model="commitForm.signOff" :label="t('Sign off')"></q-checkbox>
        <q-checkbox dense size="xs" v-model="commitForm.skipHooks" label="Skip hooks"></q-checkbox></div>
      <div class="text-caption m-muted q-mt-xs">Author {{status.authorName}} &lt;{{status.authorEmail}}&gt;; committer {{status.committerName || '(git user.name is not set)'}}</div>
      <div class="row q-gutter-x-sm q-mt-xs">
        <q-btn dense unelevated no-caps color="primary" label="Commit" :disable="!commitForm.summary || !groups.staged.length || !canWrite" :loading="busy === 'commit'" @click="commit(false)" id="DevCommit"></q-btn>
        <q-btn dense flat no-caps label="Commit and Push" :disable="!commitForm.summary || !groups.staged.length || !canWrite" @click="commit(true)"></q-btn>
      </div>
    </div>
    <m-dev-git-conflict v-if="conflictPath && gitLoaded" class="col" :ws="this" :path="conflictPath"></m-dev-git-conflict>
    <div v-else class="col column no-wrap">
      <template v-if="diff"><div class="text-caption q-px-sm q-py-xs">{{diff.path}}{{diff.staged ? ' (staged)' : ''}}</div>
        <div v-if="hunks && hunks.path === diff.path && hunks.list.length" class="row q-gutter-xs q-px-sm q-pb-xs" id="DevHunks">
          <q-chip v-for="(hunk, index) in hunks.list" :key="index" dense square :data-hunk="index">{{hunkLabel(hunk)}}
            <q-btn v-if="!hunks.staged" dense flat no-caps size="sm" label="Stage" :disable="!canWrite" @click="hunkWrite('stage', index)"></q-btn>
            <q-btn v-if="hunks.staged" dense flat no-caps size="sm" label="Unstage" :disable="!canWrite" @click="hunkWrite('unstage', index)"></q-btn>
            <q-btn v-if="!hunks.staged" dense flat no-caps size="sm" label="Discard" :disable="!canWrite" @click="hunkWrite('discard', index)"></q-btn>
          </q-chip>
        </div>
        <m-diff-view class="col" :original="diff.original" :modified="diff.modified" :file-name="diff.path"></m-diff-view></template>
      <div v-else class="col flex flex-center m-muted">Choose a file to see its change.</div>
    </div>
  </div>
  <div class="col row no-wrap m-dev-body" v-if="tab === 'commits'">
    <q-list dense class="m-dev-side scroll" id="DevCommits">
      <q-item v-if="logPath" dense><q-item-section class="text-caption">History of {{logPath}}</q-item-section>
        <q-item-section side><q-btn dense flat no-caps size="sm" label="All" @click="history('')"></q-btn></q-item-section></q-item>
      <q-item v-for="commit in log" :key="commit.id" clickable @click="openCommit(commit)" :active="commitDetail && commitDetail.id === commit.id">
        <q-item-section><q-item-label class="ellipsis">{{commit.subject}}</q-item-label>
          <q-item-label caption>{{commit.shortId}} · {{commit.authorName}} · {{commit.date.slice(0, 10)}}</q-item-label></q-item-section>
        <q-item-section side v-if="logStates[commit.id]"><q-badge :color="stateColor(logStates[commit.id])" :label="logStates[commit.id]"
            class="cursor-pointer" @click.stop="openChecks(commit.id)" :data-state="logStates[commit.id]"></q-badge></q-item-section>
      </q-item>
      <q-item v-if="logMore" clickable @click="loadLog(true)" id="DevLogMore"><q-item-section class="text-caption">More commits…</q-item-section></q-item>
    </q-list>
    <div class="col column no-wrap" v-if="commitDetail">
      <div class="row items-center no-wrap q-gutter-x-xs q-px-sm q-pt-xs" id="DevCommitActions">
        <span class="text-caption m-dev-mono">{{String(commitDetail.id).slice(0, 12)}}</span><q-space></q-space>
        <q-btn dense flat no-caps size="sm" label="Copy id" @click="copyId"></q-btn>
        <q-btn dense flat no-caps size="sm" label="Browse files" @click="browseTree('')"></q-btn>
        <q-btn v-if="commitOnServer" dense flat no-caps size="sm" label="Open on the server" type="a" :href="commitOnServer" target="_blank"
            rel="noopener noreferrer" id="DevCommitOnServer"></q-btn>
        <q-btn dense flat no-caps size="sm" label="Branch here" :disable="!canWrite" @click="newBranch(commitDetail.id)"></q-btn>
        <q-btn v-if="advanced" dense flat no-caps size="sm" label="Tag here" :disable="tier !== 'full'" @click="tagHere"></q-btn>
        <q-btn dense flat no-caps size="sm" :label="t('Cherry-pick')" :disable="tier !== 'full'" @click="replay('cherry-pick')"></q-btn>
        <q-btn dense flat no-caps size="sm" label="Revert" :disable="tier !== 'full'" @click="replay('revert')"></q-btn>
      </div>
      <div v-if="tree" class="col row no-wrap" id="DevCommitTree">
        <q-list dense class="m-dev-side scroll">
          <q-item v-if="tree.path" clickable @click="browseTree(tree.path.split('/').slice(0, -1).join('/'))"><q-item-section>..</q-item-section></q-item>
          <q-item v-for="entry in tree.entries" :key="entry.path" clickable @click="browseFile(entry)">
            <q-item-section avatar style="min-width: 0"><q-icon :name="entry.dir ? 'sym_o_folder' : 'sym_o_description'" size="xs"></q-icon></q-item-section>
            <q-item-section>{{entry.name}}</q-item-section></q-item>
        </q-list>
        <m-code-editor v-if="tree.file" class="col" :model-value="tree.file.text" :file-name="tree.file.path" read-only height="100%"></m-code-editor>
        <div v-else class="col flex flex-center m-muted">Files at {{String(commitDetail.id).slice(0, 9)}}<q-btn dense flat no-caps label="Close" @click="tree = null"></q-btn></div>
      </div>
      <pre v-if="!tree" class="q-ma-sm m-dev-mono" style="white-space: pre-wrap">{{commitDetail.message}}</pre>
      <q-list dense v-if="!tree"><q-item v-for="file in commitDetail.files" :key="file.path" clickable @click="commitDiff(file)">
        <q-item-section side class="m-file-status" :class="'m-file-status-' + file.status">{{file.status}}</q-item-section><q-item-section>{{file.path}}</q-item-section>
      </q-item></q-list>
      <m-diff-view v-if="diff && !tree" class="col" :original="diff.original" :modified="diff.modified" :file-name="diff.path"></m-diff-view>
    </div>
  </div>
  <!-- made once DevAideGit.js has loaded: a stable slot resolves its components once, so one made before would keep
      m-dev-git-checks an unknown element -->
  <q-dialog v-if="gitLoaded" :model-value="!!checksCommit" @update:model-value="(open) => { if (!open) checksCommit = null; }">
    <q-card style="width: 52rem; max-width: 95vw"><m-dev-git-checks v-if="checksCommit" :ws="this" :commit-id="checksCommit" @close="checksCommit = null"></m-dev-git-checks></q-card>
  </q-dialog>
  <q-dialog v-model="artifactGoto.open" aria-labelledby="DevGotoArtifactTitle">
    <q-card style="width: 44rem; max-width: 95vw">
      <q-card-section class="q-pb-none"><h2 class="text-h6 q-my-none" id="DevGotoArtifactTitle">Go to artifact</h2></q-card-section>
      <q-card-section><q-input dense outlined autofocus v-model="artifactGoto.text" label="Artifact name" hint="Use a name or abbreviation, such as UserAccount or UsrAcct."
          debounce="200" @update:model-value="searchArtifacts" @keyup.enter="gotoArtifact(artifactGoto.results[0])" id="DevGotoArtifactInput"></q-input></q-card-section>
      <q-card-section v-if="artifactGoto.loading" role="status" class="m-muted">Searching artifacts…</q-card-section>
      <q-card-section v-else-if="artifactGoto.error" role="alert"><p class="text-negative">{{artifactGoto.error}}</p><q-btn flat no-caps label="Try again" @click="searchArtifacts"></q-btn></q-card-section>
      <q-card-section v-else-if="!artifactGoto.results.length" class="m-muted" role="status">{{artifactGoto.text.length &lt; 2 ? 'Enter at least two characters to find an entity, service, screen or other artifact.' : 'No artifacts match. Try a shorter name or a different abbreviation.'}}</q-card-section>
      <q-list dense class="scroll" style="max-height: 50vh"><q-item v-for="artifact in artifactGoto.results" :key="artifact.id" clickable @click="gotoArtifact(artifact)">
        <q-item-section><q-item-label>{{artifact.shortName}} <span class="m-muted">{{artifact.kind}}</span></q-item-label>
          <q-item-label caption>{{artifact.component}}{{artifact.upstream ? '' : ' · site'}} · {{artifact.name}}</q-item-label></q-item-section></q-item></q-list>
      <q-card-actions align="right"><q-btn flat no-caps label="Cancel" v-close-popup></q-btn></q-card-actions>
    </q-card>
  </q-dialog>
  <q-dialog v-model="goto.open" aria-labelledby="DevGotoTitle">
    <q-card style="width: 40rem; max-width: 95vw">
      <q-card-section class="q-pb-none"><h2 class="text-h6 q-my-none" id="DevGotoTitle">{{ t('Go to file') }}</h2></q-card-section>
      <q-card-section><q-input dense outlined autofocus v-model="goto.filter" label="File name or path"
          @keyup.enter="gotoFile(gotoMatches[0])" id="DevGotoInput"></q-input></q-card-section>
      <q-card-section v-if="goto.loading" role="status" class="m-muted">Loading files…</q-card-section>
      <q-card-section v-else-if="goto.error" role="alert"><p class="text-negative">{{goto.error}}</p><q-btn flat no-caps label="Try again" @click="openGoto"></q-btn></q-card-section>
      <q-card-section v-else-if="!gotoMatches.length" class="m-muted" role="status">{{goto.filter ? 'No files match. Try a shorter name or another part of the path.' : 'This root has no files to open.'}}</q-card-section>
      <q-list dense class="scroll" style="max-height: 50vh"><q-item v-for="path in gotoMatches" :key="path" clickable @click="gotoFile(path)">
        <q-item-section>{{path}}</q-item-section></q-item></q-list>
      <q-card-actions align="right"><q-btn flat no-caps label="Cancel" v-close-popup></q-btn></q-card-actions>
    </q-card>
  </q-dialog>
</div>`
    };

    // An artifact's doc (plans/archive/Autodoc.md), as the Docs screen shows it, in an editor's Doc tab: the Markdown with its
    // diagrams and the button that copies it; a link to another doc opens it here, Back returns, and Open in Docs opens
    // the Docs screen at it. stamp: a value that changes when the artifact was saved, to make the doc again.
    const artifactDoc = {
        name: "mDevArtifactDoc",
        props: { base: { type: String, required: true }, artifactId: String, docPath: String, stamp: [Object, String, Number] },
        data() { return { doc: null, error: "", loading: false, trail: [], current: null }; },
        watch: {
            artifactId() { this.trail = []; this.load(this.start()); },
            docPath() { this.trail = []; this.load(this.start()); },
            stamp() { this.load(this.current || this.start()); }
        },
        mounted() { this.load(this.start()); },
        methods: {
            start() { return this.docPath ? { docPath: this.docPath } : { artifactId: this.artifactId || "" }; },
            load(params) {
                this.current = params;
                this.loading = true;
                return moqui.request(this.base + "/artifactDoc", { params }).then((result) => {
                    this.loading = false;
                    const answer = result && result.json;
                    if (answer && answer.markdown) { this.doc = answer; this.error = ""; }
                    else this.error = (answer && (answer.errors || answer.errorMessage)) || moqui.l10n.localize("There is no doc of this artifact.");
                }, (err) => { this.loading = false; this.error = String((err && err.message) || err); });
            },
            onLink(link) {
                const path = pure.docPathOfLink(link.href);
                if (!path) return;
                link.preventDefault();
                if (this.current) this.trail.push(this.current);
                this.load({ docPath: path });
            },
            back() { const previous = this.trail.pop(); if (previous) this.load(previous); }
        },
        template: `
<div class="m-dev-artifact-doc q-pa-sm" id="DevArtifactDoc">
  <div class="row items-center q-gutter-x-sm q-mb-xs">
    <q-btn v-if="trail.length" dense flat no-caps icon="arrow_back" label="Back" @click="back" id="DevDocBack"></q-btn>
    <span v-if="doc" class="text-caption m-muted">{{doc.docPath}}</span>
    <q-space></q-space>
    <q-linear-progress v-if="loading" indeterminate style="width: 6rem"></q-linear-progress>
    <a v-if="doc" :href="'/qapps/dev/Artifacts/Doc/' + doc.docPath" target="_blank" class="text-caption">Open in Docs</a>
  </div>
  <div v-if="error" class="text-negative" id="DevDocError">{{error}}</div>
  <m-markdown v-else-if="doc" :text="doc.markdown" :base-path="doc.basePath" copyable @link="onLink"></m-markdown>
</div>`
    };

    const libraryPanel = {
        props: {ctx: Object, rootId: String, path: String, attachable: Boolean},
        data() {
            return {open: false, busy: false, error: "", catalog: null, query: "", packages: [], pkg: "",
                releases: [], release: null, id: "", entry: "", target: "client", review: null};
        },
        methods: {
            async action(fn) {
                if (this.busy) return;
                this.busy = true; this.error = "";
                try { await fn(); } catch (err) { this.error = String(err.message || err); }
                finally { this.busy = false; }
            },
            request(operation, params) {
                return this.ctx.post("manageLibrary", Object.assign({rootId: this.rootId, path: this.path, operation}, params))
                    .then(answer => {
                        if (answer.result == null) throw new Error(answer.errors || answer.errorMessage || "Library operation failed");
                        return answer.result;
                    });
            },
            async list() {
                const answer = await this.ctx.get("libraries", {rootId: this.rootId, path: this.path});
                if (!answer.result) throw new Error(answer.errors || answer.errorMessage || "Could not read component libraries");
                this.catalog = answer.result;
            },
            async show() {
                this.open = true;
                this.target = this.attachable ? "client" : "server";
                await this.action(() => this.list());
            },
            search() {
                return this.action(async () => {
                    this.packages = await this.request("search", {query: this.query});
                    this.release = null; this.releases = []; this.review = null;
                });
            },
            pick(name) {
                return this.action(async () => {
                    this.pkg = name; this.entry = name; this.id = name.split("/").pop().replace(/[^a-zA-Z0-9_-]/g, "-");
                    this.releases = await this.request("versions", {package: name});
                    // the newest stable release that passes: not a prerelease, not deprecated, licensed and cooled
                    this.release = this.releases.find(item => item.allowed && item.cooled && !item.prerelease && !item.deprecated) || null;
                });
            },
            prepare() {
                return this.action(async () => { this.review = await this.request("prepare", {entry: this.entry, libraryId: this.id,
                    version: this.release.version, target: this.target}); });
            },
            apply() {
                return this.action(async () => {
                    await this.request("apply", {token: this.review.token});
                    this.review = null; this.releases = []; this.packages = [];
                    await this.list(); this.ctx.note("Library applied");
                });
            },
            moduleCall(id) { return "ec.resource.script('component://" + this.catalog.component + "/script/libs/" + id + ".js')"; }
        },
        template: `
<div>
  <q-btn dense flat no-caps icon="sym_o_library_books" label="Libraries" @click="show"></q-btn>
  <q-dialog v-model="open"><q-card style="width: 48rem; max-width: 95vw">
    <q-card-section class="row items-center"><strong>Libraries {{catalog ? ' · ' + catalog.component : ''}}</strong>
      <q-space></q-space><q-btn flat round dense icon="close" v-close-popup aria-label="Close"></q-btn></q-card-section>
    <q-linear-progress v-if="busy" indeterminate></q-linear-progress>
    <q-card-section v-if="error" class="text-negative">{{error}}</q-card-section>
    <q-card-section v-if="catalog">
      <div v-if="!catalog.libraries.length">This component has no declared libraries.</div>
      <div v-for="lib in catalog.libraries" :key="lib.id" class="q-mb-sm"><b>{{lib.id}}</b> · {{lib.entry}}
        <div v-if="lib.targets.includes('server')"><code>{{moduleCall(lib.id)}}</code></div>
        <div v-if="lib.targets.includes('client')"><code>moqui.libraries['{{catalog.component}}/{{lib.id}}']</code>
          <q-btn v-if="attachable" flat dense no-caps label="Use on this screen"
            @click="$emit('attach', catalog.component + '/' + lib.id); open=false"></q-btn></div>
      </div>
    </q-card-section>
    <q-card-section v-if="catalog && catalog.canManage && !review" class="q-gutter-sm">
      <q-input dense outlined label="Search npm" v-model="query" @keyup.enter="search"></q-input>
      <q-btn no-caps label="Search" :disable="!query || busy" @click="search"></q-btn>
      <q-select v-if="packages.length" label="Package" :options="packages" option-label="name" option-value="name"
        emit-value map-options :model-value="pkg" @update:model-value="pick"></q-select>
      <template v-if="releases.length">
        <q-select label="Release" v-model="release" :options="releases"
          :option-label="r => r.version + ' · ' + (r.date || '').slice(0,10) + ' · ' + r.license + (!r.allowed ? ' · license needs review' : '') + (!r.cooled ? ' · within cooldown' : '') + (r.prerelease ? ' · prerelease' : '') + (r.deprecated ? ' · deprecated' : '')"></q-select>
        <q-input dense label="Library ID" v-model="id"></q-input><q-input dense label="Package entry point" v-model="entry"></q-input>
        <q-select label="Target" v-model="target" :options="['client','server','both']"></q-select>
        <q-btn color="primary" no-caps label="Prepare for review" :disable="busy || !release || !release.allowed || !release.cooled" @click="prepare"></q-btn>
      </template>
    </q-card-section>
    <q-card-section v-if="review">
      <div v-if="review.packages.length" class="q-mb-md"><strong>Packages in this bundle</strong>
        <div v-for="pkg in review.packages" :key="pkg.name + pkg.version">{{pkg.name}}@{{pkg.version}} · {{pkg.license}}</div>
      </div>
      <div v-for="file in review.changes" :key="file.path">
      <q-expansion-item :label="file.path" :caption="file.size + ' bytes'"><pre style="overflow:auto">{{file.diff || file.sha256}}</pre></q-expansion-item>
      </div><q-btn flat no-caps label="Back" :disable="busy" @click="review=null"></q-btn>
      <q-btn color="primary" no-caps label="Apply reviewed changes" :disable="busy" @click="apply"></q-btn></q-card-section>
  </q-card></q-dialog>
</div>`
    };

    // hemp: dev-aide:outline/DesignedBy
    // "Designed by" on the entity, service and screen views (plans/archive/Dev-HEMP.md 3.5, 6): the design items that
    // name the artifact or one of its parts (get#HempDesignedBy over the index, through the Workspace's designedBy
    // transition), each with how it names it and Trace, the Artifact Browser on it; nothing shown while none does.
    const designedBy = {
        name: "mDevDesignedBy",
        props: { base: { type: String, required: true }, artifactId: String },
        data() { return { designers: [], truncated: false }; },
        watch: { artifactId() { this.load(); } },
        mounted() { this.load(); },
        methods: {
            load() {
                if (!this.artifactId) { this.designers = []; return Promise.resolve(); }
                return moqui.request(this.base + "/designedBy", { params: { artifact: this.artifactId } }).then((result) => {
                    const answer = (result && result.json) || {};
                    this.designers = answer.designers || [];
                    this.truncated = !!answer.truncated;
                }, () => { this.designers = []; });
            }
        },
        template: `
<div v-if="designers.length" class="m-dev-designed-by text-caption row items-center q-gutter-x-sm q-my-xs" id="DevDesignedBy">
  <span class="text-weight-medium">Designed by</span>
  <span v-for="row in designers" :key="row.id" class="row items-center no-wrap q-gutter-x-xs">
    <span class="m-dev-mono">{{row.reference}}</span><span class="m-muted">({{row.how}})</span>
    <a :href="row.traceUrl" target="_blank">Trace</a>
  </span>
  <span v-if="truncated" class="m-muted">and more</span>
</div>`
    };

    devAide.components = { "m-dev-libraries": libraryPanel, "m-dev-workspace": workspace, "m-dev-artifact-doc": artifactDoc,
        "m-dev-designed-by": designedBy };

    // Load the code editor widgets, then register the workspace on the running application.
    devAide.start = () => moqui.loadScript("/js/WebrootCode.js", null, () => !!(moqui.codeEditor && moqui.codeEditor.components))
        .then(() => {
            const qvt = moqui.qvt;
            if (qvt && qvt.registerLate) Object.keys(devAide.components).forEach((name) => qvt.registerLate(name, devAide.components[name]));
            if (root.document && !root.document.getElementById("m-dev-aide-style")) {
                const style = root.document.createElement("style");
                style.id = "m-dev-aide-style";
                // from 1024 px the workspace fills the page to the footer: the page is held at its min-height (the window
                // less the header and any reserved space), and each element between it and the workspace is a
                // column that fills it, its other children keeping their height; no guess at the header's height
                style.textContent = ".m-dev-workspace{min-height:28rem}" +
                    "@media (min-width:1024px){:is(.q-page,.m-float-screen):has(.m-dev-workspace){display:flex;flex-direction:column;height:0}" +
                    ":is(.q-page,.m-float-screen) :has(.m-dev-workspace){display:flex;flex-direction:column;flex:1 1 auto;min-height:0}" +
                    ":is(.q-page,.m-float-screen) :has(.m-dev-workspace)>:not(.m-dev-workspace):not(:has(.m-dev-workspace)){flex-shrink:0}" +
                    ".m-dev-workspace{flex:1 1 auto}}" +
                    ".m-dev-repo-bar{row-gap:4px}.m-dev-side{width:280px;min-width:200px;border-right:1px solid var(--m-border,rgba(0,0,0,.12))}" +
                    ".m-dev-side .m-drawer-resize{right:0}.m-dev-side .m-drawer-resize:after{left:6px}" +
                    "#DevRail{flex:none;width:max-content;flex-wrap:nowrap}#DevRail .q-btn{flex:auto}" +
                    ".m-dev-stack.row{flex-direction:column;overflow:auto}.m-dev-stack .m-dev-side{width:auto;max-height:40vh;min-height:12rem}" +
                    ".m-dev-stack .m-dev-main{min-height:60vh}.m-dev-stack #DevRail{max-width:100%;flex-wrap:wrap}" +
                    ".m-dev-editor-tabs{overflow-x:auto;border-bottom:1px solid var(--m-border,rgba(0,0,0,.12))}" +
                    ".m-dev-editor-tab{padding:2px 4px 2px 10px;cursor:pointer;max-width:14rem;border-right:1px solid var(--m-border,rgba(0,0,0,.08))}" +
                    ".m-dev-editor-tab.active{background:var(--m-surface-2,rgba(127,127,127,.12))}.m-dev-dirty{margin-left:4px;color:#e2a400}" +
                    ".m-dev-status-bar,.m-dev-file-status{min-height:24px;border-top:1px solid var(--m-border,rgba(0,0,0,.12))}" +
                    ".m-dev-problems{max-height:30%;overflow:auto;border-top:1px solid var(--m-border,rgba(0,0,0,.12))}" +
                    ".m-dev-mono{font-family:ui-monospace,Menlo,Consolas,monospace;font-size:12px}" +
                    ".m-dev-change .m-file-status{width:1.2em;text-align:center}" +
                    ".m-dev-view{overflow:auto;min-height:0}.m-dev-guided .m-dev-main{width:100%}" +
                    ".m-dev-side .q-tree{padding-right:8px;overflow:hidden}.m-dev-status-bar>span{white-space:nowrap}" +
                    // below 1024 px it reads only: the tree above the file, the bar wrapping
                    "@media (max-width:1023px){.m-dev-body.row{flex-direction:column}.m-dev-workspace{height:auto}" +
                    ".m-dev-side{width:auto;max-height:40vh;border-right:none;border-bottom:1px solid var(--m-border,rgba(0,0,0,.12))}" +
                    ".m-dev-main{min-height:60vh}.m-dev-repo-bar .q-select{min-width:0!important;flex:1 1 12rem}}";
                root.document.head.appendChild(style);
            }
        });

    if (typeof module !== "undefined" && module.exports) module.exports = devAide;
})(typeof window !== "undefined" ? window : globalThis);
