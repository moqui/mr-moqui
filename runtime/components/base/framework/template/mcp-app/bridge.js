/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// The app side of the MCP Apps bridge (io.modelcontextprotocol/ui): JSON-RPC 2.0 over postMessage with the host that
// frames the panel. The panel reads what the host sends (the tool's input and result, the host context) and asks only
// for a read tool to be called again and a link of this server to be opened; it never reaches the server itself, and
// it holds no button that writes (docs/ai/MCP.md, Apps).
(function () {
    "use strict";
    const PROTOCOL = "2026-01-26";
    const pending = new Map();
    const handlers = {};
    let nextId = 1;
    let hostContext = {};
    const post = (message) => window.parent.postMessage(Object.assign({ jsonrpc: "2.0" }, message), "*");
    const request = (method, params) => new Promise((resolve, reject) => {
        const id = nextId++;
        pending.set(id, { resolve, reject });
        post({ id, method, params: params || {} });
    });
    const notify = (method, params) => post({ method, params: params || {} });
    const on = (method, fn) => { (handlers[method] = handlers[method] || []).push(fn); };
    const emit = (method, params) => (handlers[method] || []).forEach((fn) => {
        try { fn(params || {}); } catch (error) { console.error(method, error); }
    });
    window.addEventListener("message", (event) => {
        // only the frame's own host speaks to it
        if (event.source !== window.parent) return;
        const message = event.data;
        if (!message || message.jsonrpc !== "2.0") return;
        if (message.id !== undefined && !message.method) {
            const waiting = pending.get(message.id);
            if (!waiting) return;
            pending.delete(message.id);
            if (message.error) waiting.reject(new Error(message.error.message || "the host refused"));
            else waiting.resolve(message.result);
            return;
        }
        if (message.method === "ui/notifications/host-context-changed") {
            hostContext = Object.assign({}, hostContext, message.params || {});
            applyTheme();
        }
        // a request of the host's: teardown and ping answered, any other refused, so the host never waits
        if (message.id !== undefined) {
            if (message.method === "ui/resource-teardown" || message.method === "ping") post({ id: message.id, result: {} });
            else post({ id: message.id, error: { code: -32601, message: "Method not found" } });
        }
        emit(message.method, message.params);
    });
    const applyTheme = () => {
        const theme = hostContext.theme === "dark" ? "dark" : "light";
        document.documentElement.dataset.theme = theme;
        emit("theme", { theme });
    };
    let lastHeight = 0;
    // the content's own height (the body's box), which shrinks as well as grows; the frame's never does
    const reportSize = () => {
        const height = Math.ceil(document.body.getBoundingClientRect().height);
        if (height === lastHeight) return;
        lastHeight = height;
        notify("ui/notifications/size-changed", { width: Math.ceil(document.documentElement.scrollWidth), height });
    };
    const start = (appInfo) => request("ui/initialize", {
        protocolVersion: PROTOCOL,
        appInfo,
        appCapabilities: {},
    }).then((result) => {
        hostContext = (result && result.hostContext) || {};
        applyTheme();
        notify("ui/notifications/initialized", {});
        if (window.ResizeObserver) new ResizeObserver(reportSize).observe(document.body);
        reportSize();
        return result;
    });
    // a link of the server the panel came from, and nowhere else
    const openLink = (url) => {
        const base = window.moquiApp && window.moquiApp.baseUrl;
        if (!base || typeof url !== "string") return Promise.reject(new Error("no link"));
        let target;
        try {
            target = new URL(url, base);
            if (target.origin !== new URL(base).origin) throw new Error("a link of this server only");
        } catch (error) {
            return Promise.reject(error instanceof TypeError ? new Error("not a link") : error);
        }
        return request("ui/open-link", { url: target.href });
    };
    window.mcpApp = {
        start,
        on,
        callTool: (name, args) => request("tools/call", { name, arguments: args || {} }),
        openLink,
        reportSize,
        hostContext: () => hostContext,
    };
})();
