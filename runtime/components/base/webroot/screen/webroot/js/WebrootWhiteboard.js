/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// A single-user file or one WikiPage collaboration room. Only attachment names cross the room.
(function (root) {
    "use strict";
    const moqui = root.moqui;
    const board = moqui.whiteboard = {};
    const base = "/libs/excalidraw/";
    const appKeys = ["viewBackgroundColor", "gridSize", "gridStep", "gridModeEnabled"];
    const imageTypes = ["image/png", "image/jpeg", "image/webp", "image/gif", "image/svg+xml"];
    const order = (a, b) => a < b ? -1 : a > b ? 1 : 0;
    const sortElements = (a, b) => order(a.index || "", b.index || "") || order(a.id, b.id);
    const newer = (a,b) => a.version > b.version || (a.version === b.version && a.versionNonce < b.versionNonce);
    const revision = e => JSON.stringify([e.id, e.version, e.versionNonce]);
    const clean = value => JSON.parse(JSON.stringify(value));
    const settings = app => Object.fromEntries(appKeys.filter(k => app[k] !== undefined).map(k => [k, app[k]]));
    // The drawing types. Never an embeddable, an iframe or a magic frame, which run a page of their own, nor an element
    // with generated HTML (customData.generationData), which Excalidraw puts in an iframe: the server refuses them too.
    const drawingTypes = new Set(["rectangle", "diamond", "ellipse", "arrow", "line", "freedraw", "text", "image", "frame"]);
    board.allowed = e => !!e && typeof e.id === "string" && !!e.id && !(e.customData && e.customData.generationData) &&
        (e.isDeleted === true || drawingTypes.has(e.type));
    /** The ids of the files the shown image elements use. */
    board.usedFiles = elements => new Set(elements.filter(e => !e.isDeleted && e.type === "image" && e.fileId).map(e => e.fileId));
    // Excalidraw's languages, each with its region; the first of a language is the one a page's bare code gets
    const boardLanguages = ["ar-SA","az-AZ","bg-BG","bn-BD","ca-ES","cs-CZ","da-DK","de-DE","el-GR","es-ES","eu-ES",
        "fa-IR","fi-FI","fr-FR","gl-ES","he-IL","hi-IN","hu-HU","id-ID","it-IT","ja-JP","kab-KAB","kk-KZ","km-KH","ko-KR",
        "ku-TR","lt-LT","lv-LV","mr-IN","my-MM","nb-NO","nl-NL","nn-NO","oc-FR","pa-IN","pl-PL","pt-BR","pt-PT","ro-RO",
        "ru-RU","si-LK","sk-SK","sl-SI","sv-SE","ta-IN","th-TH","tr-TR","uk-UA","vi-VN","zh-CN","zh-HK","zh-TW"];
    /** The Excalidraw language closest to a page's (es → es-ES, zh_TW → zh-TW, es-MX → es-ES), else English. */
    board.language = lang => {
        const [language, region] = String(lang || "en").replace("_", "-").split("-");
        const code = language.toLowerCase() + (region ? "-" + region.toUpperCase() : "");
        return boardLanguages.includes(code) ? code : boardLanguages.find(c => c.split("-")[0] === language.toLowerCase()) || "en";
    };
    function winners(map) {
        const found = new Map();
        for (const e of map.values()) if (!found.has(e.id) || newer(e, found.get(e.id))) found.set(e.id, e);
        return found;
    }
    board.read = doc => [...winners(doc.getMap("elements")).values()].filter(board.allowed).sort(sortElements);
    // A tombstone a reseeded board keeps of a deleted element (its id and revision, no shape): the editor's own copy of
    // the element, deleted at that revision, or nothing when the editor never had it.
    board.shown = (elements, local) => elements.flatMap(e => {
        if (!e.isDeleted || e.x !== undefined) return [e];
        const mine = local && local.get(e.id);
        return mine ? [{...mine, isDeleted: true, version: e.version, versionNonce: e.versionNonce}] : [];
    });
    // The server refuses an update of more than board@max-update-bytes (1 MiB), and with it the page's board. An element takes
    // up to about three times the bytes of its JSON there.
    const updateChars = 300000;
    /** Writes the changed elements and settings. Many are written as several updates, with sent called after each but the last. */
    board.write = (doc, elements, appState, origin, sent) => {
        const map = doc.getMap("elements"), app = doc.getMap("app"), latest = winners(map);
        const parts = [[]];
        let size = 0;
        for (const e of elements) {
            if (!board.allowed(e) || (latest.has(e.id) && !newer(e, latest.get(e.id)))) continue;
            // the server takes no update with a link that a click on the board would not open
            const text = JSON.stringify(e.link && !e.isDeleted ? {...e, link: linkOf(e.link)} : e);
            if (size && size + text.length > updateChars) { parts.push([]); size = 0; }
            size += text.length;
            parts[parts.length - 1].push(JSON.parse(text));
        }
        parts.forEach((changed, part) => {
            doc.transact(() => {
                const replace = new Set(changed.map(e => e.id));
                if (replace.size) {
                    for (const [key, e] of map.entries()) if (replace.has(e.id)) map.delete(key);
                    for (const e of changed) map.set(revision(e), e);
                }
                if (!part) for (const [key, value] of Object.entries(settings(appState))) if (app.get(key) !== value) app.set(key, value);
            }, origin);
            if (sent && part < parts.length - 1) sent();
        });
    };
    function localUrl(value) {
        const url = new URL(value, root.location.href);
        if (url.origin !== root.location.origin || !["http:", "https:"].includes(url.protocol)) throw Error("A local URL is required");
        return url.href;
    }
    function dataUrl(blob) {
        return new Promise((resolve, reject) => {
            const reader = new FileReader();
            reader.onload = () => resolve(reader.result);
            reader.onerror = () => reject(reader.error);
            reader.readAsDataURL(blob);
        });
    }
    async function fetchJson(url, options) {
        const reply = await moqui.fetchHere(localUrl(url), Object.assign({ credentials: "same-origin" }, options));
        if (!reply.ok) {
            const told = await reply.json().catch(() => null);
            throw Error((told && typeof told.errors === "string" && told.errors) || "Request failed (" + reply.status + ")");
        }
        const data = await reply.json();
        if (data.error || (data.errors && data.errors.length)) throw Error(String(data.error || data.errors));
        return data;
    }
    // The drawing bundle, with what it reads as it starts: where its fonts are, and whether the pack of CJK ones is installed.
    board.load = async () => {
        // without the record of installed packs, draw CJK text in the system font rather than not open
        if (root.MoquiBoardCjk === undefined) root.MoquiBoardCjk = await fetchJson("/libs/fonts-extra/installed.json")
            .then(packs => Array.isArray(packs) && packs.includes("excalidraw-cjk"), () => false);
        root.EXCALIDRAW_ASSET_PATH = new URL(base, root.location.href).href;
        await moqui.loadScript(base + "editor.js", null, () => !!root.MoquiBoardEditor);
        return root.MoquiBoardEditor;
    };
    // Excalidraw's own repair of elements from elsewhere (missing or malformed fields), so one bad element does not stop
    // the board drawing; an element it cannot read is left out.
    board.restore = elements => {
        const E = root.MoquiBoardEditor;
        if (!E || !E.restoreElements) return elements;
        try { return E.restoreElements(elements, null, {refreshDimensions: false, repairBindings: true}); }
        catch (err) {
            console.warn("m-whiteboard: elements not restored together, one at a time:", err);
            return elements.flatMap(e => { try { return E.restoreElements([e], null); } catch (one) { return []; } });
        }
    };
    /** An image of a board, read from this server: the file as Excalidraw keeps it. filesUrl has {name}, or ends where the name goes. */
    board.image = async (filesUrl, id, ref) => {
        const name = typeof ref === "string" ? ref : ref.attachmentName;
        if (!filesUrl || !name || /[\\/]/.test(name) || name === "." || name === "..") throw Error(moqui.t("Invalid image attachment"));
        const response = await moqui.fetchHere(localUrl(filesUrl.includes("{name}") ? filesUrl.replace("{name}", encodeURIComponent(name)) :
            filesUrl + encodeURIComponent(name)));
        if (!response.ok) throw Error(moqui.t("Image attachment unavailable"));
        let blob = await response.blob();
        const mimeType = imageTypes.includes(blob.type) ? blob.type : ref.mimeType;
        if (!imageTypes.includes(mimeType)) throw Error(moqui.t("Unsupported image attachment"));
        if (blob.type !== mimeType) blob = blob.slice(0, blob.size, mimeType);
        return {id, mimeType, dataURL: await dataUrl(blob), created: 1};
    };
    // a socket client whose frames name the call and the leg by which a meeting's board is read
    const inMeeting = (client, callSessionId, callLegId) => ({
        isOpen: () => client.isOpen(), onState: fn => client.onState(fn), registerListener: (topic, fn) => client.registerListener(topic, fn),
        send: frame => client.send({...frame, callSessionId, callLegId})
    });

    // ---- a board's picture on a page that is no board (moqui.board, WebrootVue.qvt.js) ----
    // A board's address is that of its screen: <Comms>/Boards/Board?wikiPageId=..., for one that a call shows with the
    // callSessionId and callLegId the page is there by. The server decides at each read, as for the screen.
    const LARGEST = 4096, TELL_MS = 250;
    // the boards this page watches, by their address
    const watched = new Map();
    const painted = new WeakMap();
    function placeOf(address) {
        const url = new URL(localUrl(address)), given = name => url.searchParams.get(name) || "";
        const wikiPageId = given("wikiPageId"), callSessionId = given("callSessionId"), callLegId = given("callLegId");
        if (!wikiPageId) throw Error("Not the address of a board: " + address);
        const path = url.pathname.replace(/^\/qapps\//, "/apps/").replace(/\/+$/, "");
        const query = new URLSearchParams({wikiPageId, ...(callSessionId && callLegId ? {callSessionId, callLegId} : {})}).toString();
        return {key: path + "?" + query, path, query, wikiPageId, callSessionId, callLegId, inCall: !!(callSessionId && callLegId)};
    }
    const sceneOf = live => ({title: null, elements: board.shown(board.read(live.doc)), app: live.doc.getMap("app").toJSON(),
        files: live.doc.getMap("files").toJSON(), images: live.images});
    async function savedScene(place) {
        const data = await fetchJson(place.path + "/board?" + place.query);
        const scene = data.scene ? JSON.parse(data.scene) : {};
        return {title: data.title || "", elements: (scene.elements || []).filter(board.allowed), app: scene.appState || {}, files: scene.files || {}, images: new Map()};
    }
    // a call's board is read by the call, which the saved scene of the page is not: from its room, once
    const roomScene = address => new Promise((resolve, reject) => {
        let end = null;
        const done = act => { clearTimeout(timer); act(); Promise.resolve().then(() => end && end()); };
        const timer = setTimeout(() => done(() => reject(Error(moqui.t("The board is unavailable")))), 20000);
        end = board.watch(address, news => done(() => news.live ? resolve(sceneOf(watched.get(placeOf(address).key))) : reject(Error(news.error))));
    });
    /**
     * Draws a board once onto a canvas, as wide as options.width (else the canvas) and as high as its drawing needs: the
     * board as it was saved, or, while the page watches it, as it is now. Answers {width, height, isEmpty, title}; the
     * title of a call's board is "" (the call's meetingBoards transition has it).
     */
    board.paint = async (address, canvas, options) => {
        const place = placeOf(address), turn = (painted.get(canvas) || 0) + 1;
        painted.set(canvas, turn);
        const E = await board.load(), live = watched.get(place.key);
        const scene = live && live.live ? sceneOf(live) : place.inCall ? await roomScene(address) : await savedScene(place);
        const elements = board.restore(scene.elements).filter(e => !e.isDeleted);
        const width = Math.max(16, Math.min(LARGEST, Math.round(Number((options || {}).width) || canvas.width)));
        const used = board.usedFiles(elements), files = {};
        await Promise.all(Object.entries(scene.files).filter(([id]) => used.has(id)).map(async ([id, ref]) => {
            if (!scene.images.has(id)) scene.images.set(id, board.image(place.path + "/image?" + place.query + "&filename=", id, ref));
            try { files[id] = await scene.images.get(id); }
            catch (err) { scene.images.delete(id); console.warn("whiteboard: image " + id + " is not shown:", err); }
        }));
        // the room of a board tells no title: a page's is read once while it is watched; a call's board has it from the call
        if (scene.title === null && !place.inCall) live.title = live.title || savedScene(place).then(saved => saved.title, () => { live.title = null; return ""; });
        const title = scene.title === null ? (!place.inCall && await live.title) || "" : scene.title;
        const drawn = elements.length ? await E.exportToCanvas({elements, files, exportPadding: 16,
            appState: {...settings(scene.app), exportBackground: true, viewBackgroundColor: scene.app.viewBackgroundColor || "#ffffff"},
            getDimensions: (w, h) => { const scale = Math.min(width / w, LARGEST / h); return {width: Math.round(w * scale), height: Math.round(h * scale), scale}; }}) : null;
        // the right to see it went while it was drawn: what was read of it is not shown
        if (live && live.refused) throw Error(live.refused);
        const size = drawn ? {width: drawn.width, height: drawn.height} : {width, height: Math.round(width * 9 / 16)};
        // of two at once the later one stays
        if (painted.get(canvas) === turn) {
            Object.assign(canvas, size);
            const context = canvas.getContext("2d");
            if (drawn) context.drawImage(drawn, 0, 0);
            else { context.fillStyle = "#ffffff"; context.fillRect(0, 0, size.width, size.height); }
        }
        return {...size, isEmpty: !drawn, title};
    };
    /**
     * Follows a board as others draw on it: listener({live: true}) once it is there and as it changes, at most four times a
     * second, for the page to paint again; {live: false, error} when it cannot be read, or no longer may be, which ends it:
     * the picture is to go then. It writes nothing and tells no pointer; those who have the board open see who looks on.
     * Answers the function that ends it.
     */
    board.watch = (address, listener) => {
        const place = placeOf(address);
        let live = watched.get(place.key);
        if (!live) {
            live = {live: false, listeners: new Set(), images: new Map(), timer: null, toldAt: 0};
            watched.set(place.key, live);
            follow(place, live).catch(err => giveUp(place, live, err));
        } else if (live.live) Promise.resolve().then(() => { if (live.listeners.has(listener)) listener({live: true}); });
        live.listeners.add(listener);
        return () => { if (live.listeners.delete(listener) && !live.listeners.size) close(place, live); };
    };
    async function follow(place, live) {
        await Promise.all([board.load(), moqui.loadScript("/libs/yjs/yjs.min.js", null, () => !!root.Yjs)]);
        if (watched.get(place.key) !== live) return;
        const client = (moqui.call && moqui.call.guest) || (moqui.webrootVue && moqui.webrootVue.notificationClient);
        if (!client) throw Error(moqui.t("The collaboration connection is unavailable"));
        const T = root.Yjs;
        live.doc = new T.Y.Doc();
        live.awareness = new T.Awareness(live.doc);
        // nothing of this one's: no name, pointer or place on the board
        live.awareness.setLocalState(null);
        live.doc.on("update", () => { if (live.live) tell(live); });
        live.provider = new moqui.coedit.Provider({
            client: place.inCall ? inMeeting(client, place.callSessionId, place.callLegId) : client, lib: T, doc: live.doc, awareness: live.awareness,
            docKey: "WikiPage:" + place.wikiPageId, readOnly: true, follows: true,
            onAccess: () => { live.live = true; tell(live); },
            onFallback: info => giveUp(place, live, Error(info.message || moqui.t("The board is unavailable")))
        });
        live.provider.start();
    }
    function tell(live) {
        if (live.timer) return;
        live.timer = setTimeout(() => {
            live.timer = null;
            live.toldAt = Date.now();
            live.listeners.forEach(fn => fn({live: true}));
        }, Math.max(0, live.toldAt + TELL_MS - Date.now()));
    }
    function giveUp(place, live, err) {
        if (watched.get(place.key) !== live) return;
        const listeners = [...live.listeners];
        live.refused = String((err && err.message) || err);
        close(place, live);
        listeners.forEach(fn => fn({live: false, error: live.refused}));
    }
    function close(place, live) {
        if (watched.get(place.key) === live) watched.delete(place.key);
        live.live = false;
        live.listeners.clear();
        clearTimeout(live.timer);
        for (const part of [live.provider, live.awareness, live.doc]) if (part) part.destroy();
    }

    // The converter (mermaid-to-excalidraw) lays a diagram out with its own pele and answers element skeletons: it needs
    // no Mermaid and puts nothing in the page.
    board.converter = async () => {
        await moqui.loadScript(base + "converter.js", null, () => !!root.MoquiBoardMermaid);
        return root.MoquiBoardMermaid;
    };
    /** What is selected, by id, and the title of the frame that takes the most of the window. */
    board.shownNow = (elements, state) => {
        const live = elements.filter(e => !e.isDeleted), picked = new Set();
        for (const e of live) if (state.selectedElementIds && state.selectedElementIds[e.id]) picked.add(e.containerId || e.id);
        // an id is a text of anyone's who drew: one of no plain form is told in quotes, cut, as the server tells it
        const told = id => /^[A-Za-z0-9_-]{1,40}$/.test(id) ? id : JSON.stringify(id.replace(/\s+/g, " ").trim().slice(0, 40));
        const ids = [...picked].map(told), zoom = (state.zoom && state.zoom.value) || 1;
        const left = -state.scrollX, top = -state.scrollY, right = left + state.width / zoom, bottom = top + state.height / zoom;
        let frame = null, most = 0;
        for (const e of live) if (e.type === "frame") {
            const area = Math.max(0, Math.min(right, e.x + e.width) - Math.max(left, e.x)) * Math.max(0, Math.min(bottom, e.y + e.height) - Math.max(top, e.y));
            if (area > most) { most = area; frame = e; }
        }
        return {...(ids.length ? {selectedShapes: ids.slice(0, 8).join(", ") + (ids.length > 8 ? " and " + (ids.length - 8) + " more" : "")} : {}),
            ...(frame ? {frameInView: told(frame.id) + (frame.name ? " " + JSON.stringify(String(frame.name).replace(/\s+/g, " ").slice(0, 60)) : "")} : {})};
    };
    /** The shapes a Mermaid source comes to, as the converter's element skeletons; one it can only draw as a picture is refused. */
    board.shapesOf = async source => {
        const made = await (await board.converter()).parseMermaidToExcalidraw(source);
        if (!made.elements.length || made.elements.some(e => e.type === "image")) throw Error("The diagram has no shapes");
        return clean(made.elements);
    };
    // The font of a text, loaded before a diagram is laid out: its words are measured then, and measured in the font that stands in they are
    // cut at both sides once their own is there. The editor registers its fonts a moment after it starts; one that does not come holds
    // nothing up.
    board.loadFont = async text => {
        try {
            for (let i = 0; i < 50 && !(await document.fonts.load("20px Excalifont", text)).length; i++) await new Promise(done => setTimeout(done, 20));
        } catch (err) { console.warn("The font of the board did not load", err); }
    };
    /** The pages a text such as "1-3, 5" names, each once and in that order; null for one that names none, or more than most. */
    board.pages = (text, most) => {
        const pages = new Set();
        for (const part of String(text || "").split(",")) {
            const range = /^\s*(\d{1,6})\s*(?:-\s*(\d{1,6})\s*)?$/.exec(part);
            const from = range ? Number(range[1]) : 0, to = range && range[2] ? Number(range[2]) : from;
            if (from < 1 || to < from || to - from >= most) return null;
            for (let page = from; page <= to; page++) pages.add(page);
        }
        return pages.size <= most ? [...pages] : null;
    };

    // ---- a drawing from a file (.excalidraw), which anyone may have written ----
    const own = (map, key) => map && typeof map === "object" && Object.prototype.hasOwnProperty.call(map, key) ? map[key] : undefined;
    const within = (value, low, high) => typeof value === "number" && value >= low && value <= high;
    const held = (value, low, high, or) => typeof value === "number" && Number.isFinite(value) ? Math.min(high, Math.max(low, value)) : or;
    const oneOf = (value, list, or) => list.includes(value) ? value : or;
    const words = (value, most) => typeof value === "string" ? value.slice(0, most) : "";
    const colorOf = (value, or) => typeof value === "string" && /^(#[0-9a-f]{3,8}|[a-z]{3,30})$/i.test(value) ? value : or;
    const far = 1000000, sideMost = 100000;
    const pointOf = p => Array.isArray(p) && within(p[0], -sideMost, sideMost) && within(p[1], -sideMost, sideMost) ? [p[0], p[1]] : null;
    const arrowheads = ["arrow", "bar", "dot", "circle", "circle_outline", "triangle", "triangle_outline", "diamond", "diamond_outline",
        "crowfoot_one", "crowfoot_many", "crowfoot_one_or_many"];
    // The addresses a click on the board opens (openLink), as the server has them for what Assist draws.
    const linkOf = link => typeof link === "string" && link.length <= 2000 && !/[\s\u0000-\u001f\u007f]/.test(link) &&
        /^(https?:\/\/|mailto:|\/(?![/\\]))/i.test(link) ? link : null;
    // elements and sceneChars: what a board may hold with the drawing added. The server reads the whole board in one script to save a
    // version, whose memory (resource-facade@script-heap-cap-mib) a board of about twice that fills. drawnPixels and fillLines: what a
    // browser draws in about two seconds each (sceneCost). Excalidraw draws each shape on a canvas of its own, as large as the shape and
    // its margin up to 16 million pixels, and hatching line by line. labelPixels: of the squares it turns arrows with a label in.
    board.sceneLimits = {elements: 4000, elementChars: 200000, sceneChars: 2000000, fillLines: 100000, drawnPixels: 300e6, labelPixels: 300e6,
        pictures: 200, pixels: 64e6, allPixels: 300e6};
    // What an element made of a file takes to draw: {pixels, fill, dashes}, the last two in lines of hatching. Of a line all grow with its
    // points: each is an edge of the outline, and hatching goes through the edges for every step over the shape and is cut where it meets
    // one, a rounded line at more edges than it has points. Of dashes the browser draws no more than a million for one shape.
    function sceneCost(made) {
        const points = made.points || [], count = points.length, sides = Math.abs(made.width) + Math.abs(made.height);
        const edges = made.roundness ? 2 * count : count, hatched = made.fillStyle !== "solid" && made.backgroundColor !== "transparent";
        const long = count ? points.reduce((sum, p, i) => i ? sum + Math.hypot(p[0] - points[i - 1][0], p[1] - points[i - 1][1]) : 0, 0) : 2 * sides;
        // the margin (getCanvasPadding of Excalidraw) is of a tiny stroke of a wide pen, or a letter of a large font, nearly all there is
        const margin = made.type === "freedraw" ? 12 * made.strokeWidth : made.type === "text" ? made.fontSize / 2 : 20;
        // and a line drawn by hand bows out to its sides, the more the longer it is
        const bow = count ? 0.015 * made.roughness : 0;
        const wide = Math.abs(made.width) + bow * Math.abs(made.height) + 2 * margin, high = Math.abs(made.height) + bow * Math.abs(made.width) + 2 * margin;
        const fit = Math.min(1, 32767 / wide, 32767 / high);
        // where a freehand stroke turns back it gets a round end, and an elbow arrow a round corner at each point, each for the time of about
        // 5,000 pixels, and more in a shape of thousands
        const turnsBack = (p, i) => i > 1 && (p[0] - points[i - 1][0]) * (points[i - 1][0] - points[i - 2][0]) + (p[1] - points[i - 1][1]) * (points[i - 1][1] - points[i - 2][1]) < 0;
        const corners = made.elbowed ? count : made.type === "freedraw" ? points.reduce((sum, p, i) => sum + (turnsBack(p, i) ? 1 : 0), 0) : 0;
        return {pixels: Math.min(16e6, wide * high * fit * fit) * (1 + count / 1000) + 5000 * corners * (1 + corners / 4000),
            fill: hatched ? (made.fillStyle === "hachure" ? 1 : 2) * sides * Math.max(Math.max(1, edges / 10) / (4 * made.strokeWidth), edges / 1000) : 0,
            dashes: made.strokeStyle === "solid" ? 0 : Math.min(1e6, long / (8 + made.strokeWidth)) / 60};
    }
    // One element made anew from the fields its type is drawn with, each held to what it may be, so that nothing else of the file
    // reaches the page or the board: no other key, no depth, no number that is none or would take a drawing without end. null for
    // one that cannot be drawn.
    function sceneElement(e) {
        const type = own(e, "type");
        if (!drawingTypes.has(type) || !within(own(e, "x"), -far, far) || !within(own(e, "y"), -far, far) ||
            !within(own(e, "width"), -sideMost, sideMost) || !within(own(e, "height"), -sideMost, sideMost)) return null;
        const round = own(e, "roundness"), corner = own(round, "type");
        const made = {type, x: e.x, y: e.y, width: e.width, height: e.height, angle: held(own(e, "angle"), -7, 7, 0),
            strokeColor: colorOf(own(e, "strokeColor"), "#1e1e1e"), backgroundColor: colorOf(own(e, "backgroundColor"), "transparent"),
            fillStyle: oneOf(own(e, "fillStyle"), ["hachure", "cross-hatch", "solid", "zigzag"], "solid"),
            strokeWidth: held(own(e, "strokeWidth"), 0.5, 100, 2), strokeStyle: oneOf(own(e, "strokeStyle"), ["solid", "dashed", "dotted"], "solid"),
            roughness: held(own(e, "roughness"), 0, 3, 1), opacity: held(own(e, "opacity"), 0, 100, 100),
            roundness: [1, 2, 3].includes(corner) ? {type: corner, ...(within(own(round, "value"), 0, 1000) ? {value: round.value} : {})} : null,
            seed: Math.floor(held(own(e, "seed"), 1, 2147483647, 1)), locked: own(e, "locked") === true, isDeleted: false, version: 1};
        if (type === "text") {
            const text = words(own(e, "text"), updateChars);
            if (!text.trim()) return null;
            Object.assign(made, {text, originalText: words(own(e, "originalText"), updateChars) || text, fontSize: held(own(e, "fontSize"), 1, 2000, 20),
                fontFamily: oneOf(own(e, "fontFamily"), [1, 2, 3, 5, 6, 7, 8, 9], 5), textAlign: oneOf(own(e, "textAlign"), ["left", "center", "right"], "left"),
                verticalAlign: oneOf(own(e, "verticalAlign"), ["top", "middle", "bottom"], "top"), lineHeight: held(own(e, "lineHeight"), 0.5, 5, 1.25),
                autoResize: own(e, "autoResize") !== false});
        } else if (type === "arrow" || type === "line" || type === "freedraw") {
            const given = own(e, "points");
            // the longest an element may be anyway: a million points are not looked at one by one
            if (!Array.isArray(given) || given.length < (type === "freedraw" ? 1 : 2) || given.length > board.sceneLimits.elementChars / 6) return null;
            made.points = given.map(pointOf);
            if (made.points.includes(null)) return null;
            // it is drawn from its points, whatever sides the file states
            const span = side => {
                let low = Infinity, high = -Infinity;
                for (const p of made.points) { low = Math.min(low, p[side]); high = Math.max(high, p[side]); }
                return high - low;
            };
            Object.assign(made, {width: span(0), height: span(1)});
            if (made.width > sideMost || made.height > sideMost) return null;
            if (type === "freedraw") {
                const pressures = own(e, "pressures");
                made.pressures = Array.isArray(pressures) && pressures.length <= given.length ? pressures.map(p => held(p, 0, 1, 0.5)) : [];
                made.simulatePressure = own(e, "simulatePressure") !== false;
            } else {
                made.startArrowhead = oneOf(own(e, "startArrowhead"), arrowheads, null);
                made.endArrowhead = oneOf(own(e, "endArrowhead"), arrowheads, null);
                // one whose parts are not upright or level is a plain arrow: Excalidraw would look for a way for each
                if (type === "arrow") made.elbowed = own(e, "elbowed") === true && made.points.every((p, i) =>
                    !i || p.some((n, side) => Math.abs(n - made.points[i - 1][side]) < 1));
            }
        } else if (type === "image") {
            const scale = own(e, "scale"), crop = own(e, "crop"), kept = ["x", "y", "width", "height", "naturalWidth", "naturalHeight"].map(key => own(crop, key));
            made.scale = Array.isArray(scale) ? [scale[0] === -1 ? -1 : 1, scale[1] === -1 ? -1 : 1] : [1, 1];
            made.crop = kept.every((n, i) => within(n, i < 2 ? 0 : 0.01, sideMost)) ?
                {x: kept[0], y: kept[1], width: kept[2], height: kept[3], naturalWidth: kept[4], naturalHeight: kept[5]} : null;
        } else if (type === "frame") made.name = words(own(e, "name"), 200) || null;
        const link = linkOf(own(e, "link"));
        made.link = link;
        // the source of a diagram, by which Edit as Mermaid knows its frame
        const source = type === "frame" ? own(own(e, "customData"), "mermaid") : null;
        if (typeof source === "string" && source.length <= 50000) made.customData = {mermaid: source};
        return made;
    }
    // A picture's data as the board uploads one, with the type its own data says; null for another. An SVG is refused that refers
    // to its own parts more than a few times: nested, those are drawn many times over.
    function scenePicture(file) {
        const data = own(file, "dataURL"), type = typeof data === "string" ? /^data:(image\/[a-z+]+);base64,[A-Za-z0-9+/]/.exec(data.slice(0, 60)) : null;
        if (!type || !imageTypes.includes(type[1])) return null;
        if (type[1] === "image/svg+xml") {
            let svg;
            try { svg = root.atob(data.slice(data.indexOf(",") + 1)); } catch (err) { return null; }
            if (svg.length > 500000 || (svg.match(/url\(|href|&#|\\|<!E/gi) || []).length > 12) return null;
        }
        return {mimeType: type[1], dataURL: data};
    }
    /**
     * What a board takes of an Excalidraw scene: {elements, files: Map(fileId: {mimeType, dataURL}), leftOut: {pages, links, pictures,
     * others}}. The elements are made anew with ids of their own, and every reference between them is to those or gone, so the same
     * drawing is added twice and nothing of the board is written over. Throws for what is no scene, or one too large to draw.
     */
    board.sceneParts = scene => {
        const given = own(scene, "elements"), limits = board.sceneLimits;
        if (own(scene, "type") !== "excalidraw" || !Array.isArray(given)) throw Error(moqui.t("This is not a drawing the board can read"));
        if (given.length > limits.elements) throw Error(moqui.t("This drawing has too many shapes to add to a board"));
        const leftOut = {pages: 0, links: 0, pictures: 0, others: 0};
        const ids = new Map(), groups = new Map(), files = new Map(), pictures = new Map(), kept = [];
        let chars = 0, lines = 0, drawn = 0;
        for (const e of given) {
            if (own(e, "isDeleted") === true) continue;
            const id = own(e, "id");
            if (own(own(e, "customData"), "generationData") !== undefined || ["embeddable", "iframe", "magicframe"].includes(own(e, "type"))) { leftOut.pages++; continue; }
            const made = typeof id === "string" && id && !ids.has(id) ? sceneElement(e) : null;
            if (!made) { leftOut.others++; continue; }
            if (made.type === "image") {
                const name = own(e, "fileId");
                if (!pictures.has(name)) {
                    const file = typeof name === "string" && files.size < limits.pictures ? scenePicture(own(own(scene, "files"), name)) : null;
                    const fileId = file ? moqui.randomId() : null;
                    if (file) files.set(fileId, file);
                    pictures.set(name, fileId);
                }
                made.fileId = pictures.get(name);
                if (!made.fileId) { leftOut.pictures++; continue; }
            }
            const size = JSON.stringify(made).length;
            if (size > limits.elementChars) { leftOut.others++; continue; }
            chars += size;
            const cost = sceneCost(made);
            if (made.type !== "frame") drawn += cost.pixels;
            if (chars > limits.sceneChars || drawn > limits.drawnPixels) throw Error(moqui.t("This drawing is too large to add to a board"));
            // past the limit the fill of one is plain and its line whole; one that takes less may follow
            for (const [part, style] of [["fill", "fillStyle"], ["dashes", "strokeStyle"]]) {
                if (lines + cost[part] > limits.fillLines) made[style] = "solid";
                else lines += cost[part];
            }
            if (own(e, "link") && !made.link) leftOut.links++;
            made.id = moqui.randomId();
            ids.set(id, made);
            kept.push([made, e]);
        }
        const refersTo = (name, types) => { const found = typeof name === "string" ? ids.get(name) : null; return found && types.includes(found.type) ? found.id : null; };
        const shapes = ["rectangle", "diamond", "ellipse"], ends = [...shapes, "text", "image", "frame"];
        const binding = value => {
            const elementId = refersTo(own(value, "elementId"), ends), at = own(value, "fixedPoint");
            return elementId ? {elementId, focus: held(own(value, "focus"), -10, 10, 0), gap: held(own(value, "gap"), 0, 1000, 1),
                ...(Array.isArray(at) && at.length === 2 && at.every(n => within(n, -10, 10)) ? {fixedPoint: [at[0], at[1]]} : {})} : null;
        };
        let ties = 4 * limits.elements;
        for (const [made, e] of kept) {
            const inGroups = own(e, "groupIds"), bound = own(e, "boundElements");
            made.groupIds = (Array.isArray(inGroups) ? inGroups.slice(0, 10) : []).filter(name => typeof name === "string").map(name => {
                if (!groups.has(name)) groups.set(name, moqui.randomId());
                return groups.get(name);
            });
            made.frameId = made.type === "frame" ? null : refersTo(own(e, "frameId"), ["frame"]);
            made.boundElements = (Array.isArray(bound) ? bound.slice(0, ties) : []).map(one => {
                const id = refersTo(own(one, "id"), ["arrow", "text"]);
                return id && id !== made.id ? {id, type: ids.get(one.id).type} : null;
            }).filter(Boolean);
            ties -= made.boundElements.length;
            if (made.type === "text") made.containerId = refersTo(own(e, "containerId"), [...shapes, "arrow"]);
            if (made.type === "arrow") Object.assign(made, {startBinding: binding(own(e, "startBinding")), endBinding: binding(own(e, "endBinding"))});
        }
        // An arrow with a label is drawn once more in a square of its longest side, to be turned, however flat it is. Past the limit a
        // label stays where it is and is no more the arrow's.
        const byId = new Map(kept.map(([made]) => [made.id, made])), counted = new Set(), loose = new Set();
        let turned = 0;
        for (const [made] of kept) {
            const arrow = made.type === "text" ? byId.get(made.containerId) : made.boundElements.some(one => one.type === "text") ? made : null;
            if (!arrow || arrow.type !== "arrow" || counted.has(arrow.id)) continue;
            counted.add(arrow.id);
            const square = Math.min(32767, Math.max(arrow.width, arrow.height) + 200) ** 2;
            if (turned + square > limits.labelPixels) loose.add(arrow.id);
            else turned += square;
        }
        if (loose.size) for (const [made] of kept) {
            if (loose.has(made.id)) made.boundElements = made.boundElements.filter(one => one.type !== "text");
            else if (loose.has(made.containerId)) made.containerId = null;
        }
        return {elements: kept.map(([made]) => made), files, leftOut};
    };
    /** The sides of a picture as the browser reads it; one it cannot read, or of more pixels than the server reads, is refused. */
    board.pictureSize = dataURL => new Promise((resolve, reject) => {
        const image = new Image(), refuse = () => reject(Error(moqui.t("This picture could not be read")));
        image.onload = () => image.naturalWidth * image.naturalHeight > board.sceneLimits.pixels ? refuse() :
            resolve({width: image.naturalWidth, height: image.naturalHeight});
        image.onerror = refuse;
        image.src = dataURL;
    });
    const defaultLibraries = ["wireframe", "flowchart"].map(name => base + "library/" + name + ".excalidrawlib");
    function serialize(elements, state, files) {
        const shown = elements.filter(e => !e.isDeleted && board.allowed(e)).slice().sort(sortElements);
        const used = board.usedFiles(shown);
        const kept = Object.fromEntries(Object.entries(files || {}).filter(([id]) => used.has(id)));
        return '{"type":"excalidraw","version":2,"elements":[\n' + shown.map(e => JSON.stringify(e)).join(",\n") + '\n],"appState":' +
            JSON.stringify(settings(state)) + ',"files":' + JSON.stringify(kept) + '}\n';
    }
    board.component = {
        name: "mWhiteboard",
        props: {
            wikiPageId: String, scene: [Object, String], readOnly: Boolean, filesUrl: String, uploadUrl: String,
            saveUrl: String, previewUrl: String, linkSchemes: Array, libraries: Array, skeleton: Array,
            // options of the SVG preview Save exports ({skipInliningFonts: true, files: {}} keeps it small)
            previewOptions: Object,
            stage: Boolean, follow: String, socketClient: Object, legId: String, meetingId:String, guestFiles:Object, userName:String
        },
        // ready: the Excalidraw API, once the board draws; link-selected: the declared link of the one element selected, or ""
        emits: ["editors", "saved", "open-link", "unfollow", "error", "ready", "link-selected"],
        data() {
            return { ready: false, canEdit: false, error: "", failed: false, source: null, editingFrame: "",
                selectedMermaid: null, selectedLink: "", previewText: "", converting: false, shown: null };
        },
        mounted() { this.open(); },
        beforeUnmount() {
            this.closed = true;
            this.answerMermaid(false);
            cancelAnimationFrame(this.queuedFrame);
            cancelAnimationFrame(this.writeFrame);
            this.flushChanges();
            clearTimeout(this.previewTimer);
            clearTimeout(this.connectTimer);
            clearTimeout(this.shownTimer);
            if (this.provider) this.provider.destroy();
            if (this.awareness) this.awareness.destroy();
            if (this.doc) this.doc.destroy();
            if (this.reactRoot) this.reactRoot.unmount();
        },
        watch: {
            readOnly() { this.draw(); },
            dark() { this.draw(); },
            follow() { this.presence(); }
        },
        computed: {
            dark() { return this.$q && this.$q.dark.isActive; },
            // what Assist is told of it with each message; of a board on a call's stage also where its tools are
            stateNow() {
                const root = (moqui.call?.appRoot?.() || "/apps/BasicComms").replace(/^\/qapps\//, "/apps/");
                return {...(this.shown || {}), ...(this.stage && this.wikiPageId ? {boardInCall: root + "/Boards/Board?wikiPageId=" + encodeURIComponent(this.wikiPageId)} : {})};
            }
        },
        methods: {
            t(text) { return moqui.t(text); },
            report(err) { this.error = String(err.message || err); this.$emit("error", this.error); },
            initial() {
                return (typeof this.scene === "string" ? JSON.parse(this.scene) : this.scene) || { elements: [], appState: {}, files: {} };
            },
            async open() {
                try {
                    moqui.loadStylesheet(base + "editor.css");
                    const lib = Promise.all([...defaultLibraries, ...(this.libraries || [])].map(async path =>
                        (await fetchJson(path)).libraryItems));
                    const loads = [lib, board.load()];
                    if (this.wikiPageId) loads.push(moqui.loadScript("/libs/yjs/yjs.min.js", null, () => !!root.Yjs));
                    const [groups] = await Promise.all(loads);
                    if (this.closed) return;
                    this.libItems = groups.flat();
                    this.metaFiles = Object.assign({}, this.initial().files);
                    this.fileJobs = new Map();
                    this.canEdit = !this.readOnly && !this.wikiPageId;
                    this.reactRoot = root.Vue.markRaw(root.MoquiBoardEditor.createRoot(this.$refs.canvas));
                    if (this.wikiPageId) this.connect();
                    else this.draw();
                } catch (err) { this.failed = true; this.report(err); }
            },
            connect() {
                const client = this.socketClient || (this.$root && this.$root.notificationClient);
                if (!client) throw Error(this.t("The collaboration connection is unavailable"));
                const T = root.Yjs;
                this.doc = root.Vue.markRaw(new T.Y.Doc());
                this.awareness = root.Vue.markRaw(new T.Awareness(this.doc));
                const name = this.userName || this.$root.userFullName || this.$root.username || this.$root.userId || this.t("Guest");
                this.awareness.setLocalStateField("user", { name, color: moqui.coedit.userColor(this.$root.userId || name), legId: this.legId });
                this.provider = root.Vue.markRaw(new moqui.coedit.Provider({ client:this.meetingId ? inMeeting(client,this.meetingId,this.legId) : client, lib: T, doc: this.doc, awareness: this.awareness,
                    docKey: "WikiPage:" + this.wikiPageId,
                    onStatus: status => { this.$emit("editors", status.peers.map(p => p.name)); this.presence(); },
                    onAccess: allowed => { clearTimeout(this.connectTimer); this.canEdit = allowed; this.draw(); this.remote(); },
                    onSaved: answer => this.$emit("saved", answer),
                    onFallback: info => { this.failed = true; this.report(info.message || this.t("The board is unavailable")); }
                }));
                this.doc.on("update", (update, origin) => {
                    if (origin !== this && !this.closed && !this.queuedFrame) this.queuedFrame = requestAnimationFrame(() => {
                        this.queuedFrame = null;
                        this.remote();
                    });
                });
                this.awareness.on("change", () => this.presence());
                this.connectTimer = setTimeout(() => {
                    if (!this.closed && !this.provider.joinedOnce) this.provider.fail("timeout", null, this.t("The collaboration connection is unavailable"));
                }, 20000);
                this.provider.start();
            },
            draw() {
                if (!this.reactRoot || this.closed || this.failed) return;
                const E = root.MoquiBoardEditor;
                if (!this.startData) {
                    const scene = this.initial();
                    const elems = this.restore(this.doc ? board.shown(board.read(this.doc)) : (scene.elements || []).filter(board.allowed));
                    this.startData = { elements: elems.length || !this.skeleton || this.doc ? elems : E.convertToExcalidrawElements(this.skeleton),
                        appState: settings(this.doc ? this.doc.getMap("app").toJSON() : scene.appState || {}), libraryItems: this.libItems };
                }
                const options = {
                    initialData: this.startData, viewModeEnabled: this.readOnly || !this.canEdit, theme: this.dark ? "dark" : "light",
                    langCode: board.language(document.documentElement.lang), aiEnabled: false, validateEmbeddable: false,
                    handleKeyboardGlobally: false, isCollaborating: !!this.doc, zenModeEnabled: this.stage || undefined,
                    UIOptions: { canvasActions: { loadScene: false, saveToActiveFile: false, export: false, saveAsImage: false } },
                    excalidrawAPI: api => {
                        if (this.api === api) return;
                        this.api = root.Vue.markRaw(api);
                        this.ready = true;
                        if (this.doc) this.remote(); else this.loadFiles(this.metaFiles);
                        this.$emit("ready", this.api);
                    },
                    onChange: (els, state, files) => this.changed(els, state, files),
                    onPointerUpdate: ({pointer, button}) => {
                        if (this.awareness) this.awareness.setLocalStateField("cursor", { pointer, button });
                    },
                    onScrollChange: (scrollX, scrollY, zoom) => {
                        if (this.awareness) this.awareness.setLocalStateField("viewport", {scrollX, scrollY, zoom: zoom.value});
                    },
                    onLinkOpen: (el, event) => { event.preventDefault(); this.openLink(el.link); }
                };
                this.reactRoot.render(E.h(E.Excalidraw, options, E.h(E.MainMenu, null,
                    E.h(E.MainMenu.DefaultItems.ClearCanvas))));
            },
            remote() {
                if (!this.api || this.closed) return;
                this.flushChanges();
                const local = new Map(this.api.getSceneElementsIncludingDeleted().map(e => [e.id, e]));
                const elems = this.restore(board.shown(board.read(this.doc), local));
                this.api.updateScene({elements: elems, appState: settings(this.doc.getMap("app").toJSON()), captureUpdate: "NEVER"});
                this.metaFiles = this.doc.getMap("files").toJSON();
                this.loadFiles(this.metaFiles);
            },
            restore(elements) { return board.restore(elements); },
            presence() {
                if (!this.api || !this.awareness || this.closed) return;
                const collaborators = new Map();
                let viewport;
                // the name and leg the server checked for each presence; a presence the server has not named is not shown
                const peers = new Map(((this.provider && this.provider.peers) || [])
                    .filter(p => p.awareness !== null && p.awareness !== undefined).map(p => [Number(p.awareness), p]));
                for (const [id, state] of this.awareness.getStates()) {
                    const peer = peers.get(Number(id));
                    if (id === this.awareness.clientID || !state.user || !peer) continue;
                    // the peer's own fields only, never spread: a pointer of finite numbers, a button, the selection's ids
                    const c = typeof state.user.color === "string" && moqui.coedit.COLOR.test(state.user.color) ? state.user.color : "#4267aa";
                    const cursor = state.cursor && typeof state.cursor === "object" ? state.cursor : {};
                    const point = cursor.pointer && typeof cursor.pointer === "object" ? cursor.pointer : null;
                    const pointer = point && Number.isFinite(point.x) && Number.isFinite(point.y)
                        ? { x: point.x, y: point.y, tool: point.tool === "laser" ? "laser" : "pointer" } : undefined;
                    const selectedElementIds = {};
                    if (state.selection && typeof state.selection === "object") {
                        for (const key of Object.keys(state.selection).slice(0, 2000)) if (state.selection[key] === true) selectedElementIds[key] = true;
                    }
                    collaborators.set(String(id), { username: peer.name, color: { stroke: c, background: c }, selectedElementIds,
                        pointer, button: cursor.button === "down" ? "down" : "up" });
                    if (this.follow && peer.legId && this.follow === peer.legId) viewport = state.viewport;
                }
                const data = { collaborators, captureUpdate: "NEVER" };
                if (viewport && Number.isFinite(viewport.zoom) && viewport.zoom > 0 && viewport.zoom <= 30 &&
                    Number.isFinite(viewport.scrollX) && Number.isFinite(viewport.scrollY)) {
                    data.appState = { scrollX: viewport.scrollX, scrollY: viewport.scrollY, zoom: {value: viewport.zoom} };
                }
                this.api.updateScene(data);
            },
            changed(els, state, files) {
                if (this.closed || this.failed) return;
                clearTimeout(this.shownTimer);
                this.shownTimer = setTimeout(() => { this.shown = board.shownNow(els, state); }, 200);
                const picked = els.filter(e => !e.isDeleted && state.selectedElementIds[e.id]);
                const frame = picked.find(e => e.type === "frame") || els.find(e => picked.some(p => p.frameId === e.id));
                this.selectedMermaid = frame && frame.customData && frame.customData.mermaid ? frame.id : null;
                const link = picked.length === 1 && this.customLink(picked[0].link) ? picked[0].link : "";
                if (link !== this.selectedLink) { this.selectedLink = link; this.$emit("link-selected", link); }
                if (this.awareness && this.previousSelection !== state.selectedElementIds) {
                    this.previousSelection = state.selectedElementIds;
                    this.awareness.setLocalStateField("selection", state.selectedElementIds);
                }
                if (this.readOnly || !this.canEdit) return;
                if (this.doc) {
                    this.pendingChanges = {els, state};
                    if (!this.writeFrame) this.writeFrame = requestAnimationFrame(() => this.flushChanges());
                }
                for (const file of Object.values(files || {})) {
                    if (!this.metaFiles[file.id] && !this.fileJobs.has(file.id)) this.queueFile(file.id, this.upload(file));
                }
            },
            flushChanges() {
                this.writeFrame = null;
                if (!this.pendingChanges || !this.doc) return;
                const {els, state} = this.pendingChanges;
                this.pendingChanges = null;
                board.write(this.doc, els, state, this, () => this.provider && this.provider.flush());
            },
            customLink(link) {
                const scheme = /^(?!javascript:|data:|file:|vbscript:|blob:)([a-z][a-z0-9+.-]*):/i.exec(link || "");
                return !!(scheme && (this.linkSchemes || []).some(s => String(s).replace(/:$/, "").toLowerCase() === scheme[1].toLowerCase()));
            },
            openLink(link) {
                if (this.customLink(link)) this.$emit("open-link", link);
                else if (/^(https?:\/\/|mailto:|\/(?![\/\\]))/i.test(link || "")) moqui.openLink(link);
            },
            queueFile(id, promise) {
                const tracked = promise.catch(err => { if (!this.closed) this.report(err); throw err; });
                this.fileJobs.set(id, tracked);
                // A failure remains visible and blocks Save until the editor is reopened.
                tracked.catch(() => {});
            },
            async upload(file) {
                const ref = await this.sendFile(file);
                if (this.closed) return;
                this.metaFiles[file.id] = ref;
                if (this.doc) this.doc.getMap("files").set(file.id, ref);
            },
            fileName(file) { return file.id + "." + ({"image/svg+xml":"svg", "image/jpeg":"jpg"}[file.mimeType] || file.mimeType.slice(6)); },
            // uploads a picture and answers its entry in the board's files, which nothing has yet
            async sendFile(file) {
                if (!this.uploadUrl || !imageTypes.includes(file.mimeType) || !String(file.dataURL).startsWith("data:" + file.mimeType + ";base64,")) throw Error(this.t("This image cannot be attached"));
                const blob = await (await fetch(file.dataURL)).blob();
                const form = new FormData();
                const name = this.fileName(file);
                form.append("file", blob, name);
                if (this.wikiPageId) form.append("wikiPageId", this.wikiPageId);
                const reply = this.guestFiles ? await this.guestFiles.upload(this.wikiPageId,blob,name) : await fetchJson(this.uploadUrl, { method: "POST", body: form, headers: this.token() });
                if (this.guestFiles && reply.filename) reply.attachmentName=reply.filename;
                if (!reply.attachmentName) throw Error(this.t("The image attachment was not saved"));
                return {attachmentName: reply.attachmentName, mimeType: file.mimeType};
            },
            // The images the board shows. One that cannot be read (removed after its element was deleted) is logged and
            // left out: it does not block Save or Download as an upload that failed does.
            loadFiles(refs) {
                const used = board.usedFiles(this.api.getSceneElements());
                for (const [id, ref] of Object.entries(refs || {})) {
                    if (!used.has(id) || this.fileJobs.has(id) || this.api.getFiles()[id]) continue;
                    this.fileJobs.set(id, this.fetchImage(id, ref).catch(err => {
                        console.warn("m-whiteboard: image " + id + " is not shown:", err);
                    }));
                }
            },
            async fetchImage(id, ref) {
                if (this.guestFiles) {
                    const name = typeof ref === "string" ? ref : ref.attachmentName;
                    if (!this.filesUrl || !name || /[\\/]/.test(name) || name === "." || name === "..") throw Error(this.t("Invalid image attachment"));
                    const data=await this.guestFiles.read(this.wikiPageId,name);
                    if (!imageTypes.includes(data.mimeType) || !data.base64 || data.errors) throw Error(this.t("Image attachment unavailable"));
                    if (!this.closed) this.api.addFiles([{id,mimeType:data.mimeType,dataURL:"data:"+data.mimeType+";base64,"+data.base64,created:1}]);
                    return;
                }
                const image = await board.image(this.filesUrl, id, ref);
                if (!this.closed) this.api.addFiles([image]);
            },
            token() { return {"X-CSRF-Token": this.$root.moquiSessionToken || moqui.sessionToken || ""}; },
            exportArgs() { return {elements: this.api.getSceneElements(), appState: this.api.getAppState(), files: this.api.getFiles()}; },
            sceneText() {
                const s = this.exportArgs();
                return serialize(s.elements, s.appState, this.metaFiles);
            },
            async save(note) {
                if (!this.canEdit || this.readOnly || !this.ready || !this.saveUrl) throw Error(this.t("The board cannot be saved"));
                await Promise.all(this.fileJobs.values());
                this.flushChanges();
                if (this.provider) {
                    this.provider.flush();
                    const until = Date.now() + 10000;
                    while (this.provider.status().state !== "synced") {
                        if (this.closed || Date.now() >= until) throw Error(this.t("Waiting for board changes to sync"));
                        await new Promise(r => setTimeout(r, 30));
                    }
                }
                const scene = this.sceneText();
                const preview = new XMLSerializer().serializeToString(await root.MoquiBoardEditor.exportToSvg(
                    Object.assign(this.exportArgs(), this.previewOptions || {})));
                const data = await fetchJson(this.saveUrl, { method: "POST", headers: Object.assign({"Content-Type":"application/json"}, this.token()),
                    body: JSON.stringify({wikiPageId: this.wikiPageId, note: note || "", scene, preview}) });
                this.$emit("saved", data);
                return data;
            },
            async download(format) {
                let blob;
                if (format === "svg" || format === "png") {
                    if (!this.api) throw Error(this.t("The board is unavailable"));
                    await Promise.all(this.fileJobs.values());
                    blob = format === "png" ? await root.MoquiBoardEditor.exportToBlob({...this.exportArgs(), mimeType:"image/png"}) :
                        new Blob([new XMLSerializer().serializeToString(await root.MoquiBoardEditor.exportToSvg(this.exportArgs()))], {type:"image/svg+xml"});
                } else {
                    format = "excalidraw";
                    blob = new Blob([this.api ? this.sceneText() : JSON.stringify(this.initial())], {type:"application/json"});
                }
                const url = URL.createObjectURL(blob);
                const link = document.createElement("a");
                link.href = url; link.download = "Board." + format; link.click();
                setTimeout(() => URL.revokeObjectURL(url), 1000);
            },
            regenerate() {
                if (!this.api || this.readOnly || !this.canEdit || !this.skeleton) return;
                this.replaceElements(this.api.getSceneElements().map(e => e.id), root.MoquiBoardEditor.convertToExcalidrawElements(this.skeleton));
            },
            replaceElements(ids, additions) {
                const drop = new Set(ids);
                const old = this.api.getSceneElementsIncludingDeleted().map(e => drop.has(e.id) ?
                    {...e, isDeleted:true, version:e.version + 1, versionNonce: Math.floor(Math.random() * 2147483647), updated:Date.now()} : e);
                this.api.updateScene({elements: old.concat(additions), captureUpdate:"IMMEDIATELY"});
                // written at once: a change that comes from the document before Excalidraw tells of this one would take it off again
                if (this.doc) {
                    this.pendingChanges = {els: this.api.getSceneElementsIncludingDeleted(), state: this.api.getAppState()};
                    this.flushChanges();
                }
            },
            editMermaid(id) {
                this.editingFrame = id || "";
                const el = this.api.getSceneElements().find(e => e.id === id);
                this.updateSource(el ? el.customData.mermaid : "flowchart LR\n    A --> B");
            },
            updateSource(value) {
                this.source = value;
                clearTimeout(this.previewTimer);
                this.previewTimer = setTimeout(() => { this.previewText = value; }, 300);
            },
            async insertMermaid() {
                if (!this.source || this.converting || this.readOnly || !this.canEdit) return;
                this.converting = true;
                try {
                    await this.placeFrame(this.source, {replaceId: this.editingFrame});
                    this.answerMermaid(true);
                    this.source = null;
                } catch (err) {
                    this.report(err);
                    if (this.source === null) this.answerMermaid(false);
                } finally { this.converting = false; }
            },
            /**
             * Converts Mermaid into a frame that keeps its source (customData.mermaid). options: links and labels give a
             * link to the shape of a node by its node id, or by its label where the converter renamed it; customData is
             * added to the frame's; the frame replaces the one with id replaceId, or the one whose customData[replaceKey]
             * equals this frame's (with its shapes). Answers the frame.
             */
            async placeFrame(source, options) {
                if (!this.api || this.readOnly || !this.canEdit) throw Error(this.t("The board cannot be changed"));
                const opts = options || {};
                await board.loadFont(source);
                const converted = await (await board.converter()).parseMermaidToExcalidraw(source);
                const E = root.MoquiBoardEditor;
                const plain = text => String(text || "").replace(/\s+/g, " ").trim();
                const links = opts.links || {};
                const byLabel = {};
                for (const [id, label] of Object.entries(opts.labels || {})) if (links[id]) byLabel[plain(label)] = links[id];
                const skeleton = converted.elements.map(e => {
                    const link = links[e.id] || (e.label && byLabel[plain(e.label.text)]) || (e.type === "text" && byLabel[plain(e.text)]);
                    return link ? {...e, link} : e;
                });
                const children = E.convertToExcalidrawElements(skeleton);
                if (!children.length) throw Error(this.t("The diagram is empty"));
                const [x, y, r, b] = E.getCommonBounds(children);
                const customData = {...(opts.customData || {}), mermaid: source};
                const shown = this.api.getSceneElements();
                const previous = shown.find(e => e.type === "frame" && (opts.replaceId ? e.id === opts.replaceId :
                    opts.replaceKey && e.customData && e.customData[opts.replaceKey] === customData[opts.replaceKey]));
                const state = this.api.getAppState();
                const fx = previous ? previous.x : -state.scrollX + 40, fy = previous ? previous.y : -state.scrollY + 40;
                const frame = E.convertToExcalidrawElements([{type:"frame", id:moqui.randomId(), name:opts.name || "Mermaid",
                    x:fx, y:fy, width:r-x+48, height:b-y+48, children:[]}], {regenerateIds:false})[0];
                Object.assign(frame, {x:fx,y:fy,width:r-x+48,height:b-y+48,customData});
                if (converted.files) this.api.addFiles(Object.values(converted.files));
                const remove = previous ? shown.filter(e => e.id === previous.id || e.frameId === previous.id).map(e => e.id) : [];
                this.replaceElements(remove, [...children.map(e => ({...e,x:fx+24+e.x-x,y:fy+24+e.y-y,frameId:frame.id})),frame]);
                return frame;
            },
            /**
             * Adds element skeletons (shapes, text, frames with their children) to the board. options.placement: "right"
             * puts them to the right of what is drawn, top-aligned with it; anything else keeps their coordinates.
             * Answers the elements added.
             */
            addElements(skeleton, options) {
                if (!this.api || this.readOnly || !this.canEdit) throw Error(this.t("The board cannot be changed"));
                let added = root.MoquiBoardEditor.convertToExcalidrawElements(skeleton || []);
                if ((options || {}).placement === "right") added = this.toRight(added);
                this.replaceElements([], added);
                return added;
            },
            // elements moved to the right of what is drawn, top-aligned with it
            toRight(added) {
                const E = root.MoquiBoardEditor, shown = this.api.getSceneElements();
                if (!added.length || !shown.length) return added;
                const [, top, right] = E.getCommonBounds(shown);
                const [left, upper] = E.getCommonBounds(added);
                return added.map(e => ({...e, x: e.x - left + right + 80, y: e.y - upper + top}));
            },
            /** Whether something can be added now: drawn, the user's to change, and with others only while connected. */
            takes() { return !!this.api && !this.readOnly && this.canEdit && !this.closed && !this.failed && (!this.provider || this.provider.joined); },
            // Pictures (a list of {id, mimeType, dataURL}) uploaded one after another, as one drawn or pasted is, and only then put
            // on the board (put): one that is refused, or a stop between two, leaves the board as it was. options: progress(n, of)
            // before the nth; stopped(), asked before each; room(), asked before the first: {images, bytes, imageBytes}, what the board
            // takes more; and unused(names), told the files uploaded for nothing. Answers false when it was stopped.
            async addFiles(files, options, put) {
                const {progress, stopped, room, unused} = options || {}, created = Date.now(), refs = new Map(), sent = [];
                const check = () => { if (!this.takes()) throw Error(this.t("The board cannot be changed")); };
                check();
                if (room && files.length) {
                    const left = await room(), sizes = files.map(({dataURL}) => (dataURL.length - dataURL.indexOf(",") - 1) * 3 / 4 - 2);
                    if (sizes.some(size => size > left.imageBytes)) throw Error(this.t("Image exceeds the board image size limit"));
                    if (files.length > left.images || sizes.reduce((sum, size) => sum + size, 0) > left.bytes)
                        throw Error(this.t("The board has no room for these pictures. Add them to a new board"));
                }
                let placed = false;
                try {
                    for (const [index, file] of files.entries()) {
                        if (stopped && stopped()) return false;
                        check();
                        if (progress) progress(index + 1, files.length);
                        sent.push(this.fileName(file));
                        refs.set(file.id, await this.sendFile(file));
                    }
                    if (stopped && stopped()) return false;
                    check();
                    const added = this.toRight(put());
                    placed = true;
                    // told of first, so that no one is shown a picture with no file, and the editor does not upload them again
                    for (const [id, ref] of refs) this.metaFiles[id] = ref;
                    if (this.doc && refs.size) this.doc.transact(() => { for (const [id, ref] of refs) this.doc.getMap("files").set(id, ref); }, this);
                    if (files.length) this.api.addFiles(files.map(({id, mimeType, dataURL}) => ({id, mimeType, dataURL, created})));
                    this.replaceElements([], added);
                    if (added.length) this.api.scrollToContent(added, {fitToContent: true, animate: false});
                    return true;
                } finally {
                    if (!placed && sent.length && unused) {
                        try { await unused(sent); } catch (err) { console.warn("m-whiteboard: files of pictures not added were left:", err); }
                    }
                }
            },
            /**
             * Adds pictures ({mimeType, base64}) to the right of what is drawn: with a title inside a frame of that name, in rows
             * of five. options: progress(n, of) and stopped(). Answers false when it was stopped, with the board as it was.
             */
            async addPictures(list, title, options) {
                const files = [], gap = 40, most = 800;
                for (const {mimeType, base64} of list) {
                    const dataURL = "data:" + mimeType + ";base64," + base64, {width, height} = await board.pictureSize(dataURL);
                    if (!width || !height) throw Error(this.t("This picture could not be read"));
                    const scale = Math.min(1, most / Math.max(width, height));
                    files.push({id: moqui.randomId(), mimeType, dataURL, width: width * scale, height: height * scale});
                }
                return this.addFiles(files, options, () => {
                    const E = root.MoquiBoardEditor, frameId = title ? moqui.randomId() : null;
                    const wide = Math.max(...files.map(f => f.width)), high = Math.max(...files.map(f => f.height));
                    const images = E.convertToExcalidrawElements(files.map((f, i) => ({type: "image", fileId: f.id, width: f.width, height: f.height,
                        x: gap + (i % 5) * (wide + gap), y: gap + Math.floor(i / 5) * (high + gap)}))).map(e => ({...e, frameId}));
                    if (!title) return images;
                    const size = {x: 0, y: 0, width: gap + Math.min(5, files.length) * (wide + gap), height: gap + Math.ceil(files.length / 5) * (high + gap)};
                    const frame = E.convertToExcalidrawElements([{type: "frame", id: frameId, name: String(title).slice(0, 200), children: [], ...size}],
                        {regenerateIds: false})[0];
                    return [...images, {...frame, ...size}];
                });
            },
            /**
             * Adds what a board takes of an Excalidraw scene (board.sceneParts), its pictures uploaded as others are, to the right of what
             * is drawn. options as for addPictures. Answers what was left out, {pages, links, pictures, others}, or null when it was stopped.
             */
            async addScene(scene, options) {
                const {elements, files, leftOut} = board.sceneParts(scene);
                const good = [], bad = new Set();
                let pixels = 0;
                for (const [id, file] of files) {
                    const size = await board.pictureSize(file.dataURL).catch(() => null);
                    pixels += size ? size.width * size.height : 0;
                    if (size && pixels <= board.sceneLimits.allPixels) good.push({id, ...file});
                    else bad.add(id);
                }
                const kept = this.restore(elements.filter(e => !bad.has(e.fileId)));
                leftOut.pictures += elements.filter(e => bad.has(e.fileId)).length;
                if (!kept.length) throw Error(this.t("This drawing has nothing a board can take"));
                const all = [...this.api.getSceneElements(), ...kept];
                if (all.length > board.sceneLimits.elements || JSON.stringify(all).length > board.sceneLimits.sceneChars)
                    throw Error(this.t("The board has no room for this drawing. Add it to a new board"));
                return await this.addFiles(good, options, () => kept) ? leftOut : null;
            },
            /**
             * The Mermaid dialog with this source in it: nothing changes until Insert diagram is pressed. Answers whether it was put on the
             * board, once the dialog is closed.
             */
            openMermaid(source) {
                this.answerMermaid(false);
                this.editingFrame = "";
                this.updateSource(source);
                return new Promise(done => { this.mermaidAsked = done; });
            },
            // one still being converted answers when it is done
            closeMermaid() {
                this.source = null;
                if (!this.converting) this.answerMermaid(false);
            },
            answerMermaid(inserted) {
                const done = this.mermaidAsked;
                this.mermaidAsked = null;
                if (done) done(inserted);
            }
        },
        render() {
            const {h, resolveComponent: c} = root.Vue;
            const btn = (label, action, opts) => h(c("q-btn"), {flat:true,dense:true,label:this.t(label),onClick:action,...opts});
            const toolbar = [];
            if (this.canEdit && !this.readOnly && this.ready && !this.stage) {
                toolbar.push(btn("Insert Mermaid", () => this.editMermaid()));
                if (this.selectedMermaid) toolbar.push(btn("Edit as Mermaid", () => this.editMermaid(this.selectedMermaid)));
                if (this.skeleton) toolbar.push(btn("Regenerate", async () => {
                    if (await moqui.confirmAction(this.t("Replace the board with the supplied shapes?"))) this.regenerate();
                }));
                if (!this.wikiPageId && this.saveUrl) toolbar.push(btn("Save", () => this.save().catch(this.report)));
            }
            if (this.selectedLink) toolbar.push(btn(this.selectedLink, () => this.openLink(this.selectedLink)));
            const dialog = this.source === null ? null : h(c("q-dialog"), {modelValue:true, "onUpdate:modelValue":v => {if (!v) this.closeMermaid();}}, () =>
                h(c("q-card"), {style:"width:min(52rem,95vw)"}, () => [
                    h(c("q-card-section"), {}, () => [h("h2", {class:"text-h6 q-my-none"}, this.t("Mermaid diagram")),
                        h(c("m-text-area"), {modelValue:this.source,"onUpdate:modelValue":this.updateSource,editorType:"code",language:"mermaid",label:this.t("Diagram source")}),
                        this.previewText && h(c("m-mermaid"), {key:this.previewText,text:this.previewText,height:"14rem"}),
                        this.editingFrame && h("p",this.t("Replacing the diagram discards hand edits to its shapes."))]),
                    h(c("q-card-actions"), {align:"right"}, () => [btn("Cancel",()=>this.closeMermaid()),
                        btn(this.editingFrame?"Replace diagram":"Insert diagram",this.insertMermaid,{loading:this.converting,color:"primary"})])
                ]));
            return h("div", {class:"m-whiteboard"}, [
                toolbar.length ? h("div",{class:"row items-center q-gutter-xs"},toolbar) : null,
                !this.ready && !this.failed ? h("p",{role:"status"},this.t("Opening board…")) : null,
                this.error ? h("p",{role:"alert",class:"text-negative"},this.error) : null,
                this.failed && this.previewUrl ? h("img",{src:this.previewUrl,alt:this.t("Board preview"),style:"max-width:100%"}) : null,
                this.failed ? btn("Download board",()=>this.download("excalidraw").catch(this.report)) : null,
                h(c("m-screen-context"), {state: this.stateNow}),
                h("div",{ref:"canvas",style:{height:this.stage?"min(62dvh,44rem)":"min(72vh,56rem)",minHeight:"16rem",display:this.failed?"none":"block"},
                    onWheel:()=>{if(this.follow)this.$emit("unfollow");},onPointerdown:()=>{if(this.follow)this.$emit("unfollow");}}), dialog
            ]);
        }
    };
})(globalThis);
