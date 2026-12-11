/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// ui://moqui/record-card: the screen tool's page (structuredContent {ok, title, path, parameters, url, text}) as a card:
// its title, the screen as the model read it, the outcome, and Open in Moqui to the page on this server. It shows; it
// never presses anything (window.mcpApp holds no write).
(function () {
    "use strict";
    const $ = (id) => document.getElementById(id);
    let url = null;

    // the screen as text, without the outcome line the screen tool ends it with, and that line
    const split = (text) => {
        const at = text.lastIndexOf("\n--- ");
        if (at < 0) return { screen: text, outcome: "" };
        return { screen: text.slice(0, at), outcome: text.slice(at + 1).split("\n")[0] };
    };

    const show = (result) => {
        const card = result && result.structuredContent && typeof result.structuredContent === "object"
            ? result.structuredContent : null;
        const fallback = (result && result.content || []).filter((part) => part.type === "text").map((part) => part.text).join("");
        const text = card && typeof card.text === "string" ? card.text : fallback;
        // what the screen tool adds after the page for the model (the session line), not the page
        const { screen, outcome } = split(text.replace(/\nsession: [^\n]*$/, ""));
        $("title").textContent = (card && card.title) || "Moqui";
        $("path").textContent = (card && card.path) || "";
        $("screen").textContent = screen;
        $("screen").hidden = !screen.trim();
        $("empty").hidden = !!screen.trim();
        const failed = (card && card.ok === false) || (result && result.isError) || outcome.startsWith("--- error");
        $("outcome").textContent = outcome.replace(/^--- /, "");
        $("outcome").className = failed ? "outcome error" : "outcome";
        $("outcome").hidden = !outcome;
        url = card && typeof card.url === "string" ? card.url : null;
        $("open").disabled = !url;
        document.body.dataset.shown = failed ? "error" : "ok";
        window.mcpApp.reportSize();
    };

    window.mcpApp.on("ui/notifications/tool-result", show);
    $("open").addEventListener("click", () => {
        if (!url) return;
        window.mcpApp.openLink(url).catch((error) => {
            $("outcome").textContent = error.message;
            $("outcome").className = "outcome error";
            $("outcome").hidden = false;
        });
    });
    window.mcpApp.start({ name: "moqui-record-card", version: "1" });
})();
