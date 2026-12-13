// The MCP Apps panels ui://moqui/report-chart and ui://moqui/record-card in a host of their own: a harness page frames
// a panel as the server makes it (template/mcp-app/<name>.html with bridge.js, its script and, for the chart, Chart.js
// in it, here by path) and plays the host side of the bridge (docs/ai/MCP.md, Apps). claude.ai and Claude Desktop
// themselves are in Testing-Needed.
spec({ server: false, timeout: 60 })

const PANEL = "/files/component/framework/template/mcp-app/"
const HOUR = 3600000
const T0 = Date.UTC(2026, 11, 1)

// the harness: the panel in a frame, the host's answers, and what the panel asked of it in window.host
function harness(app = "report-chart") {
    return `<!doctype html><html><body>
        <iframe id="panel" style="width:720px;height:420px;border:0"></iframe>
        <script>
        const frames = (scale) => [{ fields: [
            { name: "time", type: "time", values: [0, 1, 2, 3].map((n) => ${T0} + n * ${HOUR}) },
            { name: "count", type: "number", labels: { service: "web" }, values: [3, 5, 2, 7].map((n) => n * scale) },
            { name: "errors", type: "number", values: [0, 1, 0, 2] },
        ] }]
        // the screen tool's page, an ai-opt-out field masked as the render masks it, and markup that must stay text
        const card = { content: [{ type: "text", text: "the page" }], isError: false, structuredContent: { ok: true,
            title: "Orders ▸ Order <b>O-7</b>", path: "/apps/Order/OrderDetail", parameters: { orderId: "O-7" },
            url: "https://moqui.test/apps/Order/OrderDetail?orderId=O-7",
            text: "path /apps/Order/OrderDetail\\n Order O-7   Status [ Placed ]\\n Card ••••\\n<img src=x onerror=alert(1)>\\n--- ok" } }
        const answer = (scale) => "${app}" === "record-card" ? card : ({ content: [{ type: "text", text: "the frames" }], isError: false,
            structuredContent: { ok: true, tool: "report_run_query",
                result: { frames: frames(scale), range: { from: ${T0}, thru: ${T0 + 3 * HOUR} } } } })
        window.host = { asked: [], sizes: [], ready: false }
        const frame = document.getElementById("panel")
        const send = (message) => frame.contentWindow.postMessage(Object.assign({ jsonrpc: "2.0" }, message), "*")
        window.addEventListener("message", (event) => {
            if (event.source !== frame.contentWindow) return
            const message = event.data
            if (message.method === "ui/initialize") {
                send({ id: message.id, result: { protocolVersion: message.params.protocolVersion,
                    hostInfo: { name: "harness", version: "1" }, hostCapabilities: {}, hostContext: { theme: "light" } } })
            } else if (message.method === "ui/notifications/initialized") {
                window.host.ready = true
                send({ method: "ui/notifications/tool-input",
                    params: { arguments: { query: { datasetId: "otel_metrics", from: "now-4h" } } } })
                send({ method: "ui/notifications/tool-result", params: answer(1) })
            } else if (message.method === "ui/notifications/size-changed") {
                window.host.sizes.push(message.params)
            } else if (message.method) {
                window.host.asked.push({ method: message.method, params: message.params })
                if (message.method === "tools/call") send({ id: message.id, result: answer(10) })
                else if (message.id !== undefined) send({ id: message.id, result: {} })
            }
        })
        Promise.all(["${app}.html", "bridge.js", "${app}.js"].map((name) =>
            fetch("${PANEL}" + name).then((response) => response.text()))).then(([html, bridge, own]) => {
            const scripts = '<script>window.moquiApp = {"baseUrl":"https://moqui.test","app":"${app}"};<\\/script>' +
                ("${app}" === "report-chart" ? '<script src="/libs/chartjs/chart.umd.min.js"><\\/script>' : '') +
                '<script>' + bridge + '<\\/script><script>' + own + '<\\/script>'
            frame.srcdoc = html.replace("<!--moqui:scripts-->", scripts)
        })
        </script></body></html>`
}

const panel = (page, fn) => page.evaluate(`(${fn})(document.getElementById("panel").contentDocument)`)

feature("the report chart draws a tool's frames, follows the host's theme and calls the read tool again on Refresh", {
    when() {
        const page = browser.newPage({ viewport: { width: 900, height: 600 } })
        page.setContent(harness())
        page.waitFor(() => window.host && window.host.ready)
        const drawn = page.waitFor(() => {
            const doc = document.getElementById("panel").contentDocument
            return doc && doc.body && doc.body.dataset.drawn
        })
        const shown = panel(page, (doc) => {
            const canvas = doc.getElementById("chart")
            return { title: doc.getElementById("title").textContent, width: canvas.width,
                refresh: doc.getElementById("refresh").disabled,
                pressed: doc.querySelector('nav [aria-pressed="true"]').dataset.view }
        })
        const sized = page.waitFor(() => window.host.sizes.length > 0 && window.host.sizes[window.host.sizes.length - 1])
        // Refresh: the same tool with the same arguments, through the host
        panel(page, (doc) => doc.getElementById("refresh").click())
        const asked = page.waitFor(() => window.host.asked.find((one) => one.method === "tools/call"))
        // the table view, of the refreshed frames
        panel(page, (doc) => doc.querySelector('nav [data-view="table"]').click())
        const table = page.waitFor(() => {
            const doc = document.getElementById("panel").contentDocument
            const cells = [...doc.querySelectorAll("#table-box tbody tr:first-child td")].map((td) => td.textContent)
            return cells.length && cells[1] === "30" && cells
        })
        // the host turns dark
        page.evaluate(() => document.getElementById("panel").contentWindow.postMessage(
            { jsonrpc: "2.0", method: "ui/notifications/host-context-changed", params: { theme: "dark" } }, "*"))
        const theme = page.waitFor(() => document.getElementById("panel").contentDocument.documentElement.dataset.theme === "dark")
        // nothing but the tool call was asked of the host: no link opened, no write
        const others = page.evaluate(() => window.host.asked.filter((one) => one.method !== "tools/call").map((one) => one.method))
        return { drawn, shown, sized, asked, table, theme, others }
    },
    then({ drawn, shown, sized, asked, table, theme, others }) {
        drawn == 'line'
        shown.title == 'otel_metrics' && shown.width > 0 && shown.refresh == false && shown.pressed == 'line'
        sized.height > 100
        asked.params.name == 'report_run_query' && asked.params.arguments.query.datasetId == 'otel_metrics'
        table.length == 3 && table[2] == '0'
        theme == true
        others.length == 0
    },
})

feature("a frame with no time draws bars, an answer that is not JSON shows nothing, and a link off the server is refused", {
    when() {
        const page = browser.newPage({ viewport: { width: 900, height: 600 } })
        page.setContent(harness())
        page.waitFor(() => window.host && window.host.ready)
        page.waitFor(() => document.getElementById("panel").contentDocument.body.dataset.drawn)
        const send = (params) => page.evaluate((params) => document.getElementById("panel").contentWindow.postMessage(
            { jsonrpc: "2.0", method: "ui/notifications/tool-result", params }, "*"), params)
        // a view chosen stays; the frames by a text field draw as bars once the view is free to follow them
        panel(page, (doc) => { doc.querySelector('nav [data-view="bar"]').click() })
        send({ content: [{ type: "text", text: JSON.stringify({ ok: true, tool: "report_run_query", result: { frames: [{ fields: [
            { name: "service", type: "string", values: ["web", "api"] },
            { name: "count", type: "number", values: [4, 9] }] }] } }) }] })
        const bars = page.waitFor(() => {
            const doc = document.getElementById("panel").contentDocument
            return doc.body.dataset.drawn === "bar" && doc.getElementById("empty").hidden
        })
        // a notice with markup stays text
        send({ structuredContent: { ok: true, tool: "report_run_query", result: { frames: [],
            notices: ["<b>bold</b> <img src=x onerror=\"window.parent.host.injected = 1\">"] } } })
        const notice = page.waitFor(() => document.getElementById("panel").contentDocument.getElementById("notices").textContent)
        send({ content: [{ type: "text", text: "not json <b>at all</b>" }], isError: true })
        const empty = page.waitFor(() => {
            const doc = document.getElementById("panel").contentDocument
            return !doc.getElementById("empty").hidden && doc.getElementById("notices").textContent
        })
        const refused = page.evaluate(() => document.getElementById("panel").contentWindow.mcpApp
            .openLink("https://elsewhere.example/x").then(() => "opened", (error) => error.message))
        const injected = panel(page, (doc) => doc.querySelectorAll("b, img").length)
        const ran = page.evaluate(() => window.host.injected || 0)
        return { bars, notice, empty, refused, injected, ran }
    },
    then({ bars, notice, empty, refused, injected, ran }) {
        notice.includes('<b>bold</b>') && notice.includes('<img src=x')
        bars == true
        empty == 'The query failed.'
        refused == 'a link of this server only'
        injected == 0 && ran == 0
    },
})

feature("the record card shows the screen's page as text, opens it in Moqui, and presses nothing", {
    when() {
        const page = browser.newPage({ viewport: { width: 900, height: 600 } })
        page.setContent(harness("record-card"))
        page.waitFor(() => window.host && window.host.ready)
        const shown = page.waitFor(() => {
            const doc = document.getElementById("panel").contentDocument
            return doc && doc.body && doc.body.dataset.shown && {
                state: doc.body.dataset.shown,
                title: doc.getElementById("title").textContent,
                path: doc.getElementById("path").textContent,
                screen: doc.getElementById("screen").textContent,
                outcome: doc.getElementById("outcome").textContent,
                markup: doc.querySelectorAll("main b, main img").length,
                buttons: [...doc.querySelectorAll("button")].map((button) => button.id),
            }
        })
        panel(page, (doc) => doc.getElementById("open").click())
        const opened = page.waitFor(() => window.host.asked.find((one) => one.method === "ui/open-link"))
        const others = page.evaluate(() => window.host.asked.filter((one) => one.method !== "ui/open-link").length)
        return { shown, opened, others }
    },
    then({ shown, opened, others }) {
        shown.state == 'ok' && shown.title == 'Orders ▸ Order <b>O-7</b>' && shown.path == '/apps/Order/OrderDetail'
        shown.screen.includes('Card ••••') && shown.screen.includes('<img src=x') && !shown.screen.includes('--- ok')
        shown.outcome == 'ok' && shown.markup == 0
        shown.buttons.length == 1 && shown.buttons[0] == 'open'
        opened.params.url == 'https://moqui.test/apps/Order/OrderDetail?orderId=O-7'
        others == 0
    },
})
