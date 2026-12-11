/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// ui://moqui/report-chart: draws report_run_query's frames (each frame's fields: name, type, labels, values) as a line
// over time, bars by a text field, or a table. Refresh calls the read tool again through the host (window.mcpApp).
(function () {
    "use strict";
    const app = window.moquiApp || {};
    const ROWS = 500;
    const PALETTE = ["#0969da", "#bf3989", "#1a7f37", "#9a6700", "#8250df", "#cf222e", "#0598bc", "#6e7781"];
    const $ = (id) => document.getElementById(id);
    let toolName = app.toolName || "report_run_query";
    let lastArguments = null;
    let frames = [];
    let view = null;
    let chart = null;

    // the service's answer: structuredContent, else the text the model read
    const answerOf = (result) => {
        if (!result) return null;
        if (result.structuredContent && typeof result.structuredContent === "object") return result.structuredContent;
        const text = (result.content || []).filter((part) => part.type === "text").map((part) => part.text).join("");
        try { return JSON.parse(text); } catch (error) { return null; }
    };
    const fieldsOf = (frame) => (frame && Array.isArray(frame.fields) ? frame.fields : []);
    const isNumber = (field) => ["number", "int", "integer", "float", "decimal", "long"].includes(String(field.type));
    const isTime = (field) => String(field.type) === "time";
    const labelOf = (field) => {
        const labels = field.labels && typeof field.labels === "object" ? Object.entries(field.labels) : [];
        const shown = (field.config && field.config.displayName) || field.name;
        return labels.length ? `${shown} {${labels.map(([key, value]) => `${key}=${value}`).join(", ")}}` : shown;
    };
    const timeText = (value) => {
        const date = new Date(typeof value === "number" ? value : String(value));
        return isNaN(date.getTime()) ? String(value) : date.toLocaleString([], { dateStyle: "short", timeStyle: "short" });
    };
    const cellText = (field, value) => {
        if (value === null || value === undefined) return "";
        if (isTime(field)) return timeText(value);
        if (typeof value === "object") return JSON.stringify(value);
        return String(value);
    };

    // the x field (a time, else a text) and the number series of every frame
    const shape = () => {
        let xTime = false;
        const series = [];
        const xs = new Map();
        for (const frame of frames) {
            const fields = fieldsOf(frame);
            const x = fields.find(isTime) || fields.find((field) => !isNumber(field));
            if (!x) continue;
            xTime = xTime || isTime(x);
            for (const field of fields.filter((field) => field !== x && isNumber(field))) {
                const points = new Map();
                (x.values || []).forEach((key, at) => {
                    const sortKey = isTime(x) ? new Date(typeof key === "number" ? key : String(key)).getTime() : String(key);
                    if (!xs.has(sortKey)) xs.set(sortKey, cellText(x, key));
                    const value = Number((field.values || [])[at]);
                    points.set(sortKey, Number.isFinite(value) ? value : null);
                });
                series.push({ label: labelOf(field), points, unit: field.unit });
            }
        }
        const keys = [...xs.keys()];
        if (xTime) keys.sort((a, b) => a - b);
        return { xTime, keys, labels: keys.map((key) => xs.get(key)), series };
    };

    const drawTable = () => {
        const box = $("table-box");
        box.textContent = "";
        const table = document.createElement("table");
        const head = table.createTHead().insertRow();
        const body = table.createTBody();
        const columns = [];
        for (const frame of frames) {
            for (const field of fieldsOf(frame)) {
                if (!columns.some((column) => column.name === field.name)) columns.push(field);
            }
        }
        for (const column of columns) {
            const th = document.createElement("th");
            th.textContent = column.name;
            head.appendChild(th);
        }
        let rows = 0;
        for (const frame of frames) {
            const fields = fieldsOf(frame);
            const length = fields.length ? (fields[0].values || []).length : 0;
            for (let at = 0; at < length && rows < ROWS; at++, rows++) {
                const row = body.insertRow();
                for (const column of columns) {
                    const field = fields.find((candidate) => candidate.name === column.name);
                    const cell = row.insertCell();
                    cell.textContent = field ? cellText(field, (field.values || [])[at]) : "";
                    if (field && isNumber(field)) cell.className = "number";
                }
            }
        }
        box.appendChild(table);
        return rows;
    };

    const drawChart = (kind) => {
        const { labels, keys, series } = shape();
        if (!series.length || !window.Chart) return false;
        const dark = document.documentElement.dataset.theme === "dark";
        const grid = dark ? "#30363d" : "#d0d7de";
        const text = dark ? "#8d96a0" : "#656d76";
        const datasets = series.map((one, index) => ({
            label: one.unit ? `${one.label} (${one.unit})` : one.label,
            data: keys.map((key) => (one.points.has(key) ? one.points.get(key) : null)),
            borderColor: PALETTE[index % PALETTE.length],
            backgroundColor: PALETTE[index % PALETTE.length] + (kind === "bar" ? "cc" : "33"),
            borderWidth: kind === "bar" ? 0 : 2,
            pointRadius: keys.length > 60 ? 0 : 2,
            spanGaps: true,
            tension: 0.2,
        }));
        if (chart) chart.destroy();
        chart = new window.Chart($("chart"), {
            type: kind,
            data: { labels, datasets },
            options: {
                responsive: true,
                maintainAspectRatio: false,
                animation: false,
                interaction: { mode: "index", intersect: false },
                plugins: { legend: { display: datasets.length > 1, labels: { color: text, boxWidth: 12 } } },
                scales: {
                    x: { ticks: { color: text, maxRotation: 0, autoSkip: true }, grid: { color: grid } },
                    y: { ticks: { color: text }, grid: { color: grid }, beginAtZero: kind === "bar" },
                },
            },
        });
        return true;
    };

    const draw = () => {
        const nothing = !frames.length;
        $("empty").hidden = !nothing;
        document.querySelectorAll("nav [data-view]").forEach((button) => {
            button.setAttribute("aria-pressed", String(button.dataset.view === view));
        });
        if (nothing) {
            $("chart-box").hidden = true;
            $("table-box").hidden = true;
        } else if (view === "table") {
            $("chart-box").hidden = true;
            $("table-box").hidden = false;
            drawTable();
        } else {
            $("table-box").hidden = true;
            $("chart-box").hidden = false;
            if (!drawChart(view)) {
                view = "table";
                return draw();
            }
        }
        document.body.dataset.drawn = view || "none";
        window.mcpApp.reportSize();
    };

    const show = (result) => {
        const answer = answerOf(result);
        const out = (answer && (answer.result || answer)) || {};
        if (answer && answer.tool) toolName = answer.tool;
        frames = Array.isArray(out.frames) ? out.frames : [];
        const range = out.range || {};
        $("range").textContent = range.from && range.thru ? `${timeText(range.from)} – ${timeText(range.thru)}` : "";
        const notices = $("notices");
        notices.textContent = "";
        const lines = (Array.isArray(out.notices) ? out.notices : []).map((notice) =>
            typeof notice === "string" ? notice : notice && (notice.text || notice.message || JSON.stringify(notice)));
        if (answer && answer.ok === false && answer.error) lines.unshift(String(answer.error));
        if (result && result.isError && !lines.length) lines.push("The query failed.");
        for (const line of lines.filter(Boolean).slice(0, 5)) {
            const p = document.createElement("p");
            p.className = "notice";
            p.textContent = line;
            notices.appendChild(p);
        }
        if (!view) {
            const { xTime, series } = shape();
            view = !series.length ? "table" : xTime ? "line" : "bar";
        }
        draw();
    };

    window.mcpApp.on("ui/notifications/tool-input", (params) => {
        lastArguments = params.arguments || null;
        $("refresh").disabled = !lastArguments;
        const query = lastArguments && lastArguments.query;
        if (query && query.datasetId) $("title").textContent = String(query.datasetId);
    });
    window.mcpApp.on("ui/notifications/tool-result", show);
    window.mcpApp.on("theme", () => { if (frames.length && view !== "table") draw(); });
    document.querySelectorAll("nav [data-view]").forEach((button) => {
        button.addEventListener("click", () => { view = button.dataset.view; draw(); });
    });
    $("refresh").addEventListener("click", () => {
        if (!lastArguments) return;
        const button = $("refresh");
        button.disabled = true;
        window.mcpApp.callTool(toolName, lastArguments).then(show, (error) => {
            show({ isError: true, content: [{ type: "text", text: JSON.stringify({ ok: false, error: error.message }) }] });
        }).finally(() => { button.disabled = false; });
    });
    window.mcpApp.start({ name: "moqui-report-chart", version: "1" });
})();
