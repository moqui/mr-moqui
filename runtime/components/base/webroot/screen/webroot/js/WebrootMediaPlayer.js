/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * The player of the /qapps shell (docs/ui/Qvt-Client.md, The player): one queue of music, books and videos for the page's life, which
 * goes on while the person moves between pages and apps. WebrootVue.qvt.js has the few lines of moqui.media that every page has, and
 * loads this file with ../css/WebrootMediaPlayer.css when something is first played, or when a queue was kept over a reload.
 *
 *   - moqui.media: play, add, pause, resume, next, previous, seek and the rest, its reactive state, and watch(fn) for progress;
 *   - m-media-bar, the shell's footer: what plays, with its buttons, over the page's foot and never over the page;
 *   - m-media-queue: the queue, in the bar's panel and on a page of its own; m-media-chapters, m-media-left and m-media-tools, for a page of a book.
 *
 * The elements that sound are the page's, not a component's: two <audio>, so that the next track is loaded before the one that plays
 * is over, and one <video>, which a page takes in place (showVideo) and which the bar shows small otherwise. They are always in the
 * document, where the Android app finds and pauses them.
 *
 * An entry says where its file is just before it is played, since an address changes with the file's revision: by a function of the
 * page, or by the path of a transition. Only a queue of the second kind can be kept over a reload.
 *
 * Entries of one group, as the files of an audiobook, are one length for the person (the whole: wholePosition, wholeLength), and stay
 * together in the queue. The position of an event is always that in the entry's own file. The chapters are those of the whole too.
 *
 * A film or a book that is played over music sets the queue aside (aside), and it is there again, paused, when that ends or is closed.
 */
(function (root) {
    "use strict";

    const moqui = root.moqui || (root.moqui = {});
    const media = moqui.media = moqui.media || {};
    const L = (text, values) => moqui.t(text, values);
    const state = media.state = media.state || root.Vue.shallowReactive({ on: false });
    const listeners = media.listeners = media.listeners || new Set();
    media.watch = media.watch || ((fn) => { listeners.add(fn); return () => listeners.delete(fn); });
    const clamp = (value, low, high) => Math.max(low, Math.min(high, value));
    const number = (value) => (typeof value === "number" && isFinite(value) && value > 0 ? value : 0);
    // a place, of which the start is one: null when none is given
    const placeOf = (value) => (typeof value === "number" && isFinite(value) && value >= 0 ? value : null);

    // seconds, but for those in ms; a spec makes them short
    const TIMES = media.TIMES = {
        // the next one is loaded when this much is left, and started so long before the end, as an element takes a moment to sound
        ahead: 20, leadMs: 5,
        // previous goes to the one before within so much of the start
        previous: 3,
        tell: 15,
        // the progress of a playing one is sent to its path this often
        sendMs: 30000,
        // the sleep timer's fade, and how far speech goes back after it
        fade: 10, sleepBack: 30,
        // a try again after a lost connection, twice as long each time up to the most; how long it is tried at all
        retryMs: 2000, retryMostMs: 30000, tryMs: 600000,
        // nothing came for so long while it should sound
        stallMs: 15000,
        // music that is still being prepared is skipped after this
        prepareMs: 60000,
        // what cannot be played is said for so long before the next one begins
        skipMs: 3000,
        // a word that is not of what plays is there for so long
        briefMs: 5000,
        // the source of an address answers within this
        askMs: 30000
    };
    // How the current entry came to be so, until its file is known: {moved: the person chose the place, isSeek: to be told as a seek,
    // isWhole: its book is meant and not this part of it, isLastChapter: at the beginning of its last chapter}, or null
    let arrival = null;
    // so many in a row that cannot be played end it
    const FAILURES_MOST = 3;
    // entries kept over a reload, from a little before the current one
    const KEPT_MOST = 1000;
    const SPEEDS = media.SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2, 2.5, 3];

    Object.assign(state, {
        items: [], index: -1, current: null,
        // isPlaying: it is to sound. status says what keeps it from that: "loading", "preparing", "waiting" (no connection), "signin",
        // "failed", "ended" or none; message has it in words
        isPlaying: false, status: "", message: "", pausedBy: "",
        position: 0, length: 0, wholePosition: 0, wholeLength: 0, chapters: [], chapter: -1, conflict: null,
        // slept: how the sleep timer was set that stopped it, until it plays again
        repeat: "off", isShuffled: false, volume: 1, isMuted: false, speed: 1, sleep: null, slept: null,
        // what kind of queue is set aside for this one, or none
        aside: "",
        isVideoTaken: false, isQueueShown: false,
        // what the source of a film says for its page alone, the versions of it, and which one plays: { index, isCopy }
        about: null, versions: [], version: null
    });

    // ---- the elements ----

    let els = null;
    // the element of the current entry, and the key of the entry whose file it has
    const now = { el: null, key: 0, at: null, isPast: false, details: null, isTold: false, toldAt: 0, fresh: 0 };
    // where the current entry is to begin once its file is known: null for where its source says
    let wanted = null;
    // the next one, loaded ahead: { key, el, details, at, isReady, tries }
    let standby = null;
    // another number with each thing that takes the place of what was under way
    let turn = 0;
    let asking = null, claim = null, tries = null, failures = 0, lastKey = 0;
    const timers = {};
    const later = (name, ms, run) => { root.clearTimeout(timers[name]); timers[name] = root.setTimeout(() => { timers[name] = 0; run(); }, ms); };
    const never = (...names) => names.forEach((name) => { root.clearTimeout(timers[name]); timers[name] = 0; });

    const elements = () => {
        if (els) return els;
        const holder = root.document.createElement("div");
        holder.id = "m-media-elements";
        holder.hidden = true;
        root.document.body.appendChild(holder);
        const make = (tag) => {
            const el = root.document.createElement(tag);
            el.preload = "auto";
            const on = (type, run) => el.addEventListener(type, () => { if (el === now.el && now.key) run(el); });
            on("loadedmetadata", onLoaded);
            on("durationchange", () => measured(now.el.duration));
            on("timeupdate", onTime);
            on("playing", onPlaying);
            on("waiting", onWaiting);
            on("ended", () => advance());
            on("error", onError);
            // Headphones that were pulled out, another app that took the sound, the Android app or the picture in picture paused it, not this script, whose state
            // is ahead of its events: it is paused also while it waits for more of its file, or it would go on by itself when that comes
            on("pause", () => { if (el.paused && state.isPlaying && !el.ended && !el.error) halt("outside"); });
            on("play", () => { if (!el.paused && !state.isPlaying && !el.ended && !go()) el.pause(); });
            el.addEventListener("loadedmetadata", () => { if (standby && standby.el === el && standby.at) el.currentTime = standby.at; });
            el.addEventListener("canplay", () => { if (standby && standby.el === el) standby.isReady = true; });
            el.addEventListener("error", () => { if (standby && standby.el === el) onStandbyError(); });
            holder.appendChild(el);
            return el;
        };
        els = { holder, audio: [make("audio"), make("audio")], video: make("video") };
        els.video.playsInline = true;
        els.video.className = "m-media-film";
        placeVideo();
        return els;
    };
    // subtitles and the like that a page added to the film
    const dropTracks = () => { if (els) Array.from(els.video.querySelectorAll("track")).forEach((track) => track.remove()); };
    const release = (el) => {
        if (!el || !el.hasAttribute("src")) return;
        el.pause();
        el.removeAttribute("src");
        el.load();
    };

    // The video's place: the page's box, else the bar's, else none. A move would pause it where the browser has no moveBefore.
    const boxes = { page: null, bar: null };
    const placeVideo = () => {
        if (!els) return;
        const isVideo = !!state.current && state.current.kind === "video";
        const to = (isVideo && ((boxes.page && boxes.page.isConnected && boxes.page) || boxes.bar)) || els.holder, el = els.video;
        state.isVideoTaken = to === boxes.page && !!to;
        if (el.parentNode === to) return;
        const wasPlaying = !el.paused;
        el.controls = false;
        if (to.moveBefore && to.isConnected && el.isConnected) to.moveBefore(el, null); else to.appendChild(el);
        if (wasPlaying && el.paused) tryPlay(el);
    };
    media.setBarBox = (box) => { boxes.bar = box; placeVideo(); };

    // ---- entries ----

    const KINDS = ["music", "book", "video"];
    const isOurs = (url) => typeof url === "string" && !!url && (/^(blob|data):/.test(url) || (/^(https?:|\/|\?|\.)/i.test(url) && !moqui.isOtherSite(url)));
    const isPath = (text) => typeof text === "string" && /^\/(?!\/)/.test(text) && !moqui.isOtherSite(text);
    const pictureOf = (url) => (isOurs(url) ? url : "");
    const chaptersOf = (list) => (Array.isArray(list) ? list : []).filter((one) => one && one.start >= 0).map((one) => ({ title: String(one.title || ""), start: Number(one.start) }))
        .sort((a, b) => a.start - b.start);
    const isSpeech = (entry) => !!entry && entry.kind !== "music";
    const entryOf = (given, options) => ({
        key: ++lastKey, id: String(given.id), kind: KINDS.includes(given.kind) ? given.kind : "music", title: String(given.title || ""), line: String(given.line || ""),
        artwork: pictureOf(given.artwork), length: number(given.length), chapters: chaptersOf(given.chapters), areTold: Array.isArray(given.chapters), start: placeOf(given.start), group: groupOf(given.group),
        source: given.source || options.source || null, progress: pathOf(given.progress || options.progress), page: pathOf(given.page || options.page), bookmark: pathOf(given.bookmark || options.bookmark),
        // what the page is of whose entry it is (its household): another page may be open when it is asked
        parameters: given.parameters || moqui.pageParametersFor(pathOf(given.source || options.source) || pathOf(given.progress || options.progress)),
        speed: speedIn(given.speed || options.speed), isSpeedByHand: !!given.isSpeedByHand, isMeasured: false, problem: "", isBegun: false, at: 0
    });
    const pathOf = (path) => (isPath(path) ? path : "");
    const speedIn = (speed) => (number(Number(speed)) ? clamp(Number(speed), 0.5, 3) : 0);
    const groupOf = (group) => (group && group.id != null ? { id: String(group.id), offset: number(group.offset), length: number(group.length), index: number(group.index), count: number(group.count), title: String(group.title || "") } : null);
    // From the first to after the last entry of the queue that are one with that at index: the parts of its group, in their order
    const unitAt = (index) => {
        const items = state.items, isOne = (a, b) => !!a && !!b && !!a.group && !!b.group && a.group.id === b.group.id && a.group.index < b.group.index;
        let from = index, to = index + 1;
        while (isOne(items[from - 1], items[from])) from--;
        while (isOne(items[to - 1], items[to])) to++;
        return [from, to];
    };
    const units = () => { const out = []; for (let i = 0; i < state.items.length; i = out[out.length - 1][1]) out.push(unitAt(i)); return out; };
    // The parts of the group at an index one after the other, by their lengths; a part without one is as long as the place of the next one says
    const lay = (index) => {
        const [from, to] = unitAt(index), parts = state.items.slice(from, to);
        if (!parts[0].group) return;
        parts.forEach((entry, n) => {
            const { offset } = entry.group, end = n + 1 < parts.length ? parts[n + 1].group.offset : offset && entry.group.length;
            if (!entry.length) entry.length = Math.max(0, end - offset);
        });
        let offset = parts[0].group.offset;
        const offsets = parts.map((entry) => { const at = offset; offset += entry.length; return at; });
        const length = parts.every((entry) => entry.length) ? offset : Math.max(offset, parts[0].group.length);
        parts.forEach((entry, n) => { entry.group = Object.assign({}, entry.group, { offset: offsets[n], length }); });
    };
    const layAll = () => units().forEach(([from]) => lay(from));
    const isSameUnit = (index, other) => { const [from, to] = unitAt(index); return other >= from && other < to; };
    const titleOf = (entry) => (entry.group && entry.group.title) || media.nameOf(entry);
    // the chapter, or the part, and the line of what plays
    const lineOf = (entry) => { const chapter = state.chapters[state.chapter]; return [(chapter && chapter.title) || (entry.group && entry.group.title ? entry.title : ""), entry.line].filter(Boolean).join(" · "); };
    // what a place is kept for: the book, not its part
    const wholeOf = (entry) => (entry.group ? "g:" + entry.group.id : "i:" + entry.id);
    // of music always that at which it was made
    const speedOf = (entry) => (isSpeech(entry) ? entry.speed || 1 : 1);
    // A speed holds for the whole group; one that the person set stands before that of a source
    const noteSpeed = (index, speed, isByHand = false) => {
        const [from, to] = unitAt(index), items = state.items.slice(from, to);
        if (!speed || (!isByHand && items.some((entry) => entry.isSpeedByHand))) return;
        items.forEach((entry) => { entry.speed = speed; entry.isSpeedByHand = isByHand; });
    };
    const entriesOf = (list, options) => Array.from(list || []).filter((one) => one && one.id != null).map((one) => entryOf(one, options));
    media.nameOf = (entry) => (entry && (entry.title || entry.line)) || L("No title");

    // Where the file is, asked just before it is played: {url, length, artwork, chapters, start, title, line}
    const ask = async (entry) => {
        const stop = new root.AbortController();
        let timer = 0;
        const late = new Promise((resolve, reject) => { timer = root.setTimeout(() => { stop.abort(); reject({ status: 0, aborted: true }); }, TIMES.askMs); });
        // of a file that this browser did not play the source may have a copy that it does
        const asked = Object.assign({ id: entry.id, kind: entry.kind }, entry.unplayedUrl ? { isUnplayed: true } : {},
            // a source that says where the person was says too what another device of theirs had
            entry.progress ? { device: moqui.mediaProgress.deviceKey() } : {});
        const answer = async () => (typeof entry.source === "function" ? entry.source(asked)
            : isPath(entry.source) ? (await moqui.request(entry.source, { method: "POST", params: asked, signal: stop.signal, pageParameters: entry.parameters })).json : null);
        try {
            const given = await Promise.race([answer(), late]);
            const details = typeof given === "string" ? { url: given } : Object.assign({}, given);
            if (Array.isArray(details.files)) Object.assign(details, await versionFor(entry, details.files));
            if (!isOurs(details.url)) throw { status: 404, message: details.message };
            return details;
        } finally { root.clearTimeout(timer); }
    };

    // ---- the version of a film that plays here ----

    // In place of one address the source of a film may say its files, with what is in them: [{ url, copyUrl, name, type, video: { codec, width, height,
    // frameRate, bitRate }, sound: { codec, channels, sampleRate, bitRate } }], the codecs as browsers name them. copyUrl is that of a copy which the server makes
    // when it is asked for, and which has the picture or the sound of the file as they are with keeps=video,audio. The browser says what it plays.
    const canPlay = (type) => !!els.video.canPlayType(type);
    const codecOf = (part) => (part && part.codec) || "";
    const typeWith = (type, codecs) => { const said = codecs.filter(Boolean).join(", "); return said ? type + '; codecs="' + said + '"' : type; };
    const playsPart = (part, kind) => !!codecOf(part) && ["mp4", "webm"].some((name) => canPlay(typeWith(kind + "/" + name, [codecOf(part)])));
    // Whether it would play without a stop, where the browser can say it
    const isSmooth = async ({ video }) => {
        const asked = root.navigator.mediaCapabilities;
        if (!asked || !asked.decodingInfo || !codecOf(video) || !video.width || !video.height) return true;
        const type = ["mp4", "webm"].map((name) => typeWith("video/" + name, [video.codec])).find(canPlay);
        if (!type) return true;
        const pixels = video.width * video.height;
        try {
            const { supported, smooth } = await asked.decodingInfo({ type: "file", video: { contentType: type, width: video.width, height: video.height, bitrate: Math.round(number(video.bitRate) || pixels * 4), framerate: number(video.frameRate) || 25 } });
            return supported && smooth;
        } catch (err) { return true; }
    };
    // The addresses to try, the best one first: a file whose picture and sound both play, as a browser plays a picture without its sound and says nothing; then a copy
    const versionsFor = async (files, wantedIndex) => {
        const { width, height } = root.screen, most = 1.1 * Math.max(720, Math.min(width, height) * (root.devicePixelRatio || 1));
        const all = await Promise.all(files.map(async (file, index) => {
            const hasVideo = playsPart(file.video, "video"), hasSound = !file.sound || playsPart(file.sound, "audio");
            const plays = file.video ? hasVideo && hasSound : canPlay(file.type || "");
            return { file, index, hasVideo, hasSound, plays, isSmooth: plays && await isSmooth(file), height: (file.video && number(file.video.height)) || 0 };
        }));
        const first = (test) => (a, b) => Number(test(b)) - Number(test(a));
        // the largest that the screen shows, else the smallest
        const bySize = (a, b) => first((one) => one.height <= most)(a, b) || (a.height <= most ? b.height - a.height : a.height - b.height) || a.index - b.index;
        const byWish = first((one) => one.index === wantedIndex);
        const own = all.filter((one) => one.plays).sort((a, b) => byWish(a, b) || first((one) => one.isSmooth)(a, b) || bySize(a, b));
        const copied = all.filter((one) => one.file.copyUrl).sort((a, b) => byWish(a, b) || first((one) => one.hasVideo)(a, b) || bySize(a, b)).slice(0, 1);
        const copies = copied.flatMap(({ file, index, hasVideo, hasSound }) => {
            const keeps = [hasVideo && "video", file.sound && hasSound && "audio"].filter(Boolean);
            return (keeps.length ? [{ url: file.copyUrl + "&keeps=" + encodeURIComponent(keeps.join(",")), index, isCopy: true }] : []).concat({ url: file.copyUrl, index, isCopy: true });
        });
        const found = own.map(({ file, index }) => ({ url: file.url, index, isCopy: false }));
        // what is chosen by hand and does not play is made for this browser before another one plays
        const isMade = files[wantedIndex] && !own.some((one) => one.index === wantedIndex);
        return isMade ? copies.concat(found) : found.concat(copies);
    };
    const versionFor = async (entry, files) => {
        elements();
        const found = (await versionsFor(files, entry.version)).find((one) => !(entry.unplayed || []).includes(one.url));
        if (!found) throw { status: 404, message: L("This browser does not play it") };
        return { url: found.url, version: { index: found.index, isCopy: found.isCopy } };
    };

    // what its source said of it goes on the entry
    const describe = (entry, details) => {
        const known = Object.assign({}, entry);
        ["title", "line"].forEach((name) => { if (details[name]) known[name] = String(details[name]); });
        if (details.artwork) known.artwork = pictureOf(details.artwork);
        if (number(details.length) && !entry.isMeasured) known.length = details.length;
        if (details.chapters) known.chapters = chaptersOf(details.chapters);
        // that it has none is known now too
        known.areTold = true;
        replace(entry.key, known);
        return known;
    };
    const replace = (key, entry) => {
        const at = state.items.findIndex((one) => one.key === key);
        if (at >= 0) state.items = state.items.map((one, i) => (i === at ? entry : one));
        if (state.current && state.current.key === key) { state.current = entry; findChapters(); findSleepEnd(); }
    };
    // where an entry goes on that was here before: a book or a film where it was, music at its start
    const cameTo = (entry) => (entry.isBegun ? (isSpeech(entry) ? entry.at : 0) : null);
    // where its source says: a number, or {id, position} of the part of its book
    const toldPlace = (entry, details) => {
        const { start } = details;
        if (!start || typeof start !== "object") return { id: entry.id, position: placeOf(start) };
        return { id: String(start.id), position: placeOf(start.position) || 0 };
    };
    const startOf = (entry, details) => { const told = toldPlace(entry, details); return [cameTo(entry), entry.start, told.id === entry.id ? told.position : null, 0].find((at) => at != null); };
    // the other part of its book that its source says to begin at, or -1
    const otherPart = (index, details) => {
        const entry = state.items[index], told = toldPlace(entry, details), [from, to] = unitAt(index);
        if (told.id === entry.id || cameTo(entry) != null || entry.start != null) return -1;
        for (let i = from; i < to; i++) if (state.items[i].id === told.id) return i;
        return -1;
    };
    // the place of the current entry, or null while its source is still to say it
    const here = () => (state.current.isBegun ? state.position : wanted);
    const setPosition = (seconds) => { const group = state.current && state.current.group; state.position = seconds; state.wholePosition = (group ? group.offset : 0) + seconds; };

    // ---- playing one ----

    const freshTries = () => ({ count: 0, since: 0, again: 0, isAsked: false, preparedSince: 0 });
    // what was under way for the current entry is over
    const settle = () => {
        turn++;
        if (asking) asking.abort();
        asking = null;
        never("retry", "swap", "stall", "prepare", "skip");
    };
    // the entry that played to its end, and the part of each group that was the last to be here, by the group's first entry
    let overKey = 0;
    const lastParts = new Map();
    const firstKey = (entry) => { const index = state.items.indexOf(entry); return index < 0 ? 0 : state.items[unitAt(index)[0]].key; };
    // The current one is left where it is; one that was played to its end begins anew
    const leaveAt = () => {
        const entry = state.current, isOver = !!entry && overKey === entry.key;
        if (entry && entry.isBegun) entry.at = isOver ? 0 : state.position;
        return isOver;
    };
    // at: null for where it was, or where its source says
    const show = (index, at) => {
        const entry = state.items[index], before = state.current, isSame = !!before && before.key === entry.key;
        wanted = at != null ? at : isSame ? here() : cameTo(entry);
        if (before && !isSame) {
            if (leaveAt() && before.group && !isSameUnit(index, state.items.indexOf(before))) lastParts.delete(firstKey(before));
            if (wholeOf(before) !== wholeOf(entry)) state.conflict = null;
        }
        if (!isSame) { dropTracks(); Object.assign(state, { about: null, versions: [], version: null }); }
        overKey = 0;
        if (entry.group) lastParts.set(state.items[unitAt(index)[0]].key, entry.key);
        state.index = index;
        state.current = entry;
        state.speed = speedOf(entry);
        setLength(entry.length);
        setPosition(wanted || 0);
        findChapters();
        findSleepEnd();
        placeVideo();
    };
    // The entry to go to for the book at an index: the part of it that was the last to be here, else its first
    const landing = (index) => {
        const [from, to] = unitAt(index), key = lastParts.get(state.items[from].key);
        for (let i = from; i < to; i++) if (state.items[i].key === key) return i;
        return from;
    };

    // Play (or, paused, get ready) the entry at a place of the queue, from a position in it, or null for where it was or its source says
    const open = async (index, { at = null, isAgain = false, by = null } = {}) => {
        let entry = state.items[index];
        if (!entry) return;
        settle();
        const my = turn, ready = standby && standby.key === entry.key && !isAgain && standby.details && !standby.isLost && !standby.el.error ? standby : null;
        if (!isAgain) {
            leave();
            tries = freshTries();
            arrival = by;
        }
        if (ready) standby = null; else dropStandby();
        const last = now.el;
        now.key = 0;
        now.isTold = false;
        now.fresh = 0;
        now.details = null;
        show(index, at);
        state.status = "loading";
        if (!isAgain) state.message = "";
        let details = ready && ready.details;
        if (!ready) {
            release(last);
            try { details = await ask(entry); } catch (err) { if (my === turn) onRefused(err); return; }
            if (my !== turn) return;
            if (details.url === entry.unplayedUrl) { giveUp(L("This browser does not play it")); return; }
        }
        // a seek while it was asked is in wanted
        const isSourced = wanted == null, whole = wholeOf(entry);
        // the revision of the place that the source said. Where the place is this browser's own, so is its revision
        if (!places.knows(whole) || (isSourced && details.revision != null)) places.known(whole, details.revision);
        const other = isSourced && arrival && arrival.isWhole ? otherPart(state.index, details) : -1;
        if (other >= 0) { open(other, { at: toldPlace(entry, details).position, by: { moved: !!arrival.moved } }); return; }
        entry = describe(entry, details);
        const start = !isSourced ? wanted : arrival && arrival.isLastChapter ? (entry.chapters.length ? entry.chapters[entry.chapters.length - 1].start : 0) : startOf(entry, details);
        entry.isBegun = true;
        entry.problem = "";
        noteSpeed(state.index, speedIn(details.speed));
        state.speed = speedOf(entry);
        const all = elements(), el = ready ? ready.el : entry.kind === "video" ? all.video : all.audio[last === all.audio[1] ? 1 : 0];
        if (last && last !== el) finish(last, !!ready);
        now.el = el;
        now.key = entry.key;
        now.details = details;
        state.about = details.about || null;
        state.versions = (details.files || []).map(({ name, video }) => ({ name: String(name || ""), height: (video && number(video.height)) || 0 }));
        state.version = details.version || null;
        now.at = ready && el.readyState > 0 ? null : start;
        now.isPast = false;
        setPosition(start);
        if (!ready) el.src = details.url;
        else if (el.readyState > 0) {
            measured(el.duration);
            if (Math.abs(el.currentTime - start) > 0.05) el.currentTime = start;
        }
        findChapter();
        tune(el);
        if (arrival && arrival.isSeek) { const { moved } = arrival; arrival = null; tell("seek", { moved }); }
        toSystem();
        keepPlace();
        if (state.isPlaying) tryPlay(el);
        else state.status = "";
    };
    // The one before ends by itself where the next one was ready, as the last moment of it is still to be heard
    const finish = (el, isEnding) => {
        if (!isEnding) { release(el); return; }
        root.setTimeout(() => { if (el !== now.el && !(standby && standby.el === el)) release(el); }, 400);
    };
    // the person's volume, less while the sleep timer lets it fade
    const volumeNow = () => { const left = state.sleep && state.sleep.at === "time" ? media.sleepLeft() : TIMES.fade; return left < TIMES.fade ? state.volume * left / TIMES.fade : state.volume; };
    const tune = (el, speed = state.speed) => {
        el.defaultPlaybackRate = el.playbackRate = speed;
        el.volume = volumeNow();
        el.muted = state.isMuted;
    };
    const tryPlay = (el) => {
        const playing = el.play();
        if (playing) playing.catch((err) => {
            if (el !== now.el || !state.isPlaying || !err || err.name !== "NotAllowedError") return;
            // the browser asks for a press of the person's own first
            halt("browser");
            say(L("Press play to start"));
        });
    };

    // so many seconds over the end are none: a length is told a little otherwise by each who measures it
    const PAST = 5;
    const onLoaded = (el) => {
        measured(el.duration);
        // A place in a book past the end of its file, as that says it: the person says how to go on, and the place stays until then
        if (now.at > el.duration + PAST && isSpeech(state.current)) {
            const at = now.at;
            halt("length");
            now.isPast = true;
            setPosition(at);
            keepPlace();
            say(L("Your place is past the end of this part. Play begins the part again"));
            return;
        }
        if (now.at) el.currentTime = Math.min(now.at, Math.max(0, (el.duration || Infinity) - 1));
        now.at = null;
        toSystem();
    };
    const setLength = (seconds) => { const { group } = state.current; state.length = seconds; state.wholeLength = group ? group.length : seconds; };
    // the file says how long it is: with it the places of the parts after it are right
    const measured = (seconds) => {
        const entry = state.current;
        if (!number(seconds)) return;
        const isNew = Math.abs(entry.length - seconds) > 0.01;
        entry.isMeasured = true;
        if (isNew) {
            entry.length = seconds;
            if (entry.group) { lay(state.index); setPosition(state.position); findChapters(); }
            state.items = state.items.slice();
            keepList();
        }
        setLength(seconds);
    };
    const onPlaying = () => {
        never("stall");
        if (!state.isPlaying) return;
        state.status = "";
        state.message = "";
        if (!now.isTold) { now.isTold = true; now.toldAt = Date.now(); const moved = !!(arrival && arrival.moved); arrival = null; tell("start", { moved }); }
        toSystem();
    };
    const onWaiting = () => {
        if (!state.isPlaying) return;
        if (!state.status) state.status = "loading";
        if (!timers.stall) later("stall", TIMES.stallMs, () => holdOn("waiting"));
    };
    const onTime = (el) => {
        const at = el.currentTime, by = at - state.position;
        if (now.at) return;
        setPosition(at);
        if (by > 0 && by < 2) {
            // it plays: what went wrong before is over
            now.fresh += by;
            if (now.fresh > 3) { failures = 0; tries = freshTries(); }
            if (timers.stall) { never("stall"); state.status = ""; }
        }
        findChapter();
        if (!state.isPlaying) return;
        if (now.isTold && Date.now() - now.toldAt >= TIMES.tell * 1000) { now.toldAt = Date.now(); tell("progress"); keepPlace(); }
        if (doSleep(el)) return;
        const left = (state.length - at) / el.playbackRate;
        if (!state.length || (state.sleep && state.sleep.at !== "time" && endsWithFile(state.sleep))) return;
        // the element for it still has the last moment of the one before
        if (left <= TIMES.ahead && now.fresh > 0.5) loadAhead();
        if (left < 1.2 && standby && standby.isReady && !timers.swap) later("swap", Math.max(0, left * 1000 - TIMES.leadMs), () => { if (standby && state.isPlaying) advance(); });
    };
    const partHere = () => state.index - unitAt(state.index)[0];
    // The chapters of all that is one with the current entry: { title, start, part, at, areTold }, start in the whole, and at in the file of the part of that
    // number. A part that has none goes on with the chapter of the one before it. Where no part has any, each is a chapter, as is one that did not say yet
    const findChapters = () => {
        const parts = state.current.group ? state.items.slice(...unitAt(state.index)) : [state.current], isByParts = !parts.some((one) => one.chapters.length);
        state.chapters = parts.flatMap(({ title, chapters, areTold, group }, part) => (chapters.length || parts.length === 1 || (areTold && !isByParts) ? chapters : [{ title, start: 0 }])
            .map((one) => ({ title: one.title, start: (group ? group.offset : 0) + one.start, part, at: one.start, areTold })));
        findChapter();
    };
    const findChapter = () => {
        const list = state.chapters, at = state.position + 0.05, part = partHere();
        let found = -1;
        for (let i = 0; i < list.length && (list[i].part < part || (list[i].part === part && list[i].at <= at)); i++) found = i;
        if (state.chapter === found) return;
        state.chapter = found;
        toSystem();
    };

    // ---- one after another ----

    const nextIndex = (isByItself) => {
        // a book is repeated from its first part
        const [from, to] = unitAt(state.index);
        if (isByItself && state.repeat === "one") return state.index + 1 < to ? state.index + 1 : from;
        // by the person it goes over the chapters of a book, and then past all of its parts
        const next = isByItself || !isSpeech(state.current) ? state.index + 1 : to;
        if (next < state.items.length) return next;
        return state.repeat === "all" ? 0 : -1;
    };
    // What follows by itself, or null: again, and the next part of a book, at 0; another book where it was or its source says
    const following = () => {
        const next = nextIndex(true);
        if (next < 0) return null;
        return next <= state.index || isSameUnit(state.index, next) ? { index: next, at: 0, by: null } : { index: landing(next), at: null, by: { isWhole: true } };
    };
    // the current one is over
    const advance = () => {
        never("swap");
        overKey = state.current.key;
        if (now.isTold) { now.isTold = false; tell("end", { position: state.length || state.position }); }
        const next = following();
        if (state.sleep && state.sleep.at !== "time" && endsWithFile(state.sleep)) {
            // Play goes on with what comes after it
            asleep();
            if (!next) { state.slept = null; state.status = "ended"; bringBackAtEnd(); return; }
            const words = state.message;
            turnTo(next.index, next.at, next.by);
            say(words);
            toSystem();
            keepPlace();
            return;
        }
        if (next) { open(next.index, next); return; }
        state.status = "ended";
        stopHere();
        toSystem();
        keepPlace();
        bringBackAtEnd();
    };
    // Load the next one into the other element, so that it can begin at once. A copy that has to be made for it is asked for here too.
    const loadAhead = async () => {
        const then = following(), next = then && state.items[then.index], current = state.current;
        if (standby || !next || next.kind === "video" || current.kind === "video" || next.problem) return;
        const mine = standby = { key: next.key, el: elements().audio.find((el) => el !== now.el), details: null, at: 0, isReady: false, tries: 0 };
        try { mine.details = await ask(next); } catch (err) { mine.isLost = true; return; }
        if (standby !== mine) return;
        // its source says another part of its book: asked again when its turn comes
        if (then.by && otherPart(then.index, mine.details) >= 0) { mine.isLost = true; return; }
        mine.at = then.at != null ? then.at : startOf(next, mine.details);
        mine.el.src = mine.details.url;
        noteSpeed(then.index, speedIn(mine.details.speed));
        tune(mine.el, speedOf(next));
    };
    const onStandbyError = async () => {
        const mine = standby;
        mine.isReady = false;
        if (mine.tries++ > 2) { mine.isLost = true; return; }
        mine.asking = new root.AbortController();
        const { reason } = await moqui.whyNoMedia(mine.el, { signal: mine.asking.signal });
        if (standby !== mine) return;
        if (reason === "ready") { mine.el.load(); return; }
        const next = state.items.find((entry) => entry.key === mine.key);
        if (reason === "unreadable" && next && noteUnplayed(next, mine.details)) { dropStandby(); loadAhead(); } else mine.isLost = true;
    };
    const dropStandby = () => {
        const mine = standby;
        standby = null;
        never("swap");
        if (mine && mine.asking) mine.asking.abort();
        if (mine && mine.el !== now.el) release(mine.el);
    };
    // after a change of the queue: what was loaded ahead may not be the next one any more
    const checkStandby = () => { const next = following(); if (standby && (!next || state.items[next.index].key !== standby.key)) dropStandby(); };

    // ---- what goes wrong ----

    const { isLater } = moqui.mediaProgress;
    // the source did not say where the file is
    const onRefused = (err) => {
        if (!isLater(err)) { giveUp((err && (typeof err.message === "string" && !(err instanceof Error) && err.message)) || ""); return; }
        if (err instanceof Error && err.name !== "AbortError" && err.name !== "TypeError") console.warn("moqui.media: the source of an address failed", err);
        holdOn(err && err.status === 401 ? "signin" : err && err.status === 503 ? "preparing" : "waiting");
    };
    const onError = async (el) => {
        const my = turn;
        if (!state.isPlaying) { now.key = 0; state.status = ""; return; }
        never("stall", "swap");
        state.status = "loading";
        asking = new root.AbortController();
        const { reason, text } = await moqui.whyNoMedia(el, { signal: asking.signal, onPreparing: (how) => { if (my === turn) preparing(how); } });
        if (my !== turn || reason === "stopped") return;
        never("prepare");
        if (!state.isPlaying) { now.key = 0; state.status = ""; return; }
        if (reason === "ready" && tries.again++ < 3) again();
        else if (reason === "network" || reason === "busy") holdOn(reason === "busy" ? "preparing" : "waiting");
        // another revision has another address, and who is signed out is told so by the source
        else if (reason === "missing" && !tries.isAsked) { tries.isAsked = true; again(); }
        else if (reason === "missing") giveUp(text);
        else if (noteUnplayed(state.current, now.details)) again();
        else giveUp(L("This browser does not play it"));
    };
    // The file of an entry is not of a kind that plays here; false for one whose source was asked for another already
    const noteUnplayed = (entry, details) => {
        if (details && details.files) { replace(entry.key, Object.assign({}, entry, { unplayed: (entry.unplayed || []).concat(details.url) })); return true; }
        if (entry.unplayedUrl || !details) return false;
        replace(entry.key, Object.assign({}, entry, { unplayedUrl: details.url }));
        return true;
    };
    const again = () => { never("retry"); if (state.isPlaying) open(state.index, { at: here(), isAgain: true }); };
    // how: { fraction, isWaiting } of a film that the server converts for this browser
    const preparing = (how) => {
        state.status = "preparing";
        state.message = !how ? L("This is being prepared. It plays as soon as it is ready")
            : how.isWaiting ? L("Preparing a version for this device. Others are prepared before it")
            : how.fraction > 0 ? L("Preparing a version for this device: {percent}%", { percent: Math.floor(how.fraction * 100) })
            : L("Preparing a version for this device");
        if (!tries.preparedSince) tries.preparedSince = Date.now();
        if (!timers.prepare && state.current.kind === "music" && nextIndex(false) >= 0 && state.items.length > 1)
            later("prepare", Math.max(0, tries.preparedSince + TIMES.prepareMs - Date.now()), () => { if (asking) asking.abort(); giveUp(L("It is not ready yet")); });
    };
    // Nobody can play now: it waits, and goes on by itself
    const holdOn = (status) => {
        if (!state.isPlaying) { now.key = 0; state.status = ""; return; }
        settle();
        if (!tries.since) tries.since = Date.now();
        if (Date.now() - tries.since > TIMES.tryMs) {
            now.key = 0;
            stopHere();
            state.status = "failed";
            say(status === "signin" ? L("Sign in again, and press play to go on") : L("It could not go on for a while. Press play to try again"));
            return;
        }
        state.status = status;
        if (status === "preparing") preparing();
        else state.message = status === "signin" ? L("Sign in again to go on") : L("No connection. It goes on by itself");
        later("retry", Math.min(TIMES.retryMostMs, TIMES.retryMs * Math.pow(2, Math.min(tries.count++, 5))), again);
    };
    // This one cannot be played. Music goes on with the next one after a moment; a part of a book or a film is not left out unasked
    const giveUp = (words) => {
        settle();
        const entry = state.current, name = media.nameOf(entry), why = words || L("It is not there any more");
        now.key = 0;
        arrival = null;
        release(now.el);
        replace(entry.key, Object.assign({}, entry, { problem: why }));
        failures++;
        const next = nextIndex(false), isMusic = entry.kind === "music";
        if (!isMusic || !state.isPlaying || next < 0 || next === state.index || failures >= Math.min(FAILURES_MOST, state.items.length)) {
            stopHere();
            state.status = "failed";
            say(isMusic && failures > 1 ? L("{count} in a row could not be played. The last: {name}. {why}", { count: failures, name, why }) : L("{name} could not be played. {why}", { name, why }));
            return;
        }
        state.status = "failed";
        say(L("{name} is skipped. {why}", { name, why }));
        later("skip", TIMES.skipMs, () => { if (state.isPlaying) open(landing(next), { by: { isWhole: true } }).then(null, (err) => console.error(err)); });
    };
    const say = (words) => { state.message = words; };
    const brief = (words) => { say(words); later("word", TIMES.briefMs, () => { if (state.message === words) say(""); }); };

    // ---- to sound or not ----

    // One sound at a time on this page and in the other tabs; false while a call goes on
    const take = () => {
        const old = claim;
        claim = null;
        if (old) old.release(false);
        if (!moqui.sound) return true;
        let by = "", mine = null;
        mine = moqui.sound.claim({ kind: state.current.kind === "video" ? "video" : "music",
            pause: (other) => { by = other; if (mine && mine === claim) onTaken(other); },
            resume: () => { if (["voice", "ring"].includes(state.pausedBy)) go({ isClaimed: true }); } });
        if (!mine.isHeld) { state.pausedBy = by; say(L("This does not play during a call")); return false; }
        claim = mine;
        return true;
    };
    const dropClaim = () => { const old = claim; claim = null; if (old) old.release(false); };
    const onTaken = (by) => {
        if (!state.isPlaying) return;
        halt(by);
        say(by === "ring" ? L("Paused while it rings") : by === "voice" ? L("Paused for the message") : by === "call" ? L("Paused for the call") : L("Paused, as something else plays"));
    };
    // It is not to sound any more
    const stopHere = () => {
        // the time of a sleep timer passes while it plays alone, also over a call of an hour
        const { sleep } = state;
        if (state.isPlaying && sleep && sleep.at === "time" && sleep.held == null) state.sleep = media.sleepLeft() > 0 ? Object.assign({}, sleep, { held: media.sleepLeft() }) : null;
        state.isPlaying = false;
        never("retry", "swap", "stall", "skip", "nap");
        feel(false);
        if (now.el && !now.el.paused) now.el.pause();
        if (now.el) now.el.volume = state.volume;
    };
    // A pause always pauses, from whatever side, and each comes here:
    //   - a button of a headset, a lock screen or a keyboard: the Media Session's pause or stop, or that of moquiDesktop.media (ACTIONS), as the bar's (media.pause);
    //   - headphones that are pulled out, and another app that takes the sound: a browser, and the Android app, pause the element, whose own event comes here;
    //     the app says pause and audio-output-lost too, and whichever comes first pauses;
    //   - a call, a ring, a voice message, a film of a page and another tab: the claim on the sound (onTaken), and the message of the tab.
    // None of them is taken for a wish for more time alone. In the last minute of the sleep timer it is that as well. What is left of the timer waits until it plays again (stopHere)
    const halt = (by) => {
        if (isLastMinute()) media.sleepMore();
        if (["preparing", "waiting", "signin", "failed"].includes(state.status)) { settle(); now.key = 0; }
        stopHere();
        state.status = "";
        state.message = "";
        state.pausedBy = by || "";
        // what is brief gives the sound back to the claim
        if (!["voice", "ring"].includes(by)) dropClaim();
        leave();
        toSystem();
        keepPlace();
    };
    const go = ({ isClaimed = false } = {}) => {
        const entry = state.current;
        if (!entry) return false;
        if (!isClaimed && !take()) return false;
        const { sleep } = state;
        if (sleep && sleep.held != null) state.sleep = Object.assign({}, sleep, { until: Date.now() + sleep.held * 1000, held: null });
        if (now.isPast) { now.isPast = false; now.at = null; now.el.currentTime = 0; setPosition(0); }
        const wasOver = state.status === "ended", status = state.status;
        state.isPlaying = true;
        state.pausedBy = "";
        state.message = "";
        state.slept = null;
        isOwner = true;
        tellTabs({ plays: true });
        if (status === "failed") { failures = 0; tries = freshTries(); }
        if (wasOver) open(entry.kind === "music" && state.index === state.items.length - 1 ? 0 : unitAt(state.index)[0], { at: 0 });
        else if (now.key === entry.key && now.el.hasAttribute("src") && !now.el.error) { tune(now.el); tryPlay(now.el); }
        else open(state.index, { at: here(), isAgain: status === "failed", by: arrival });
        toSystem();
        return true;
    };

    // ---- progress (moqui.media.watch) ----

    // moved: the person went there on purpose
    const tell = (type, { position = state.position, moved = false } = {}) => {
        const entry = state.current;
        if (!entry) return;
        hear({ type, position, moved });
        // not before its source said which revision the place there has: the start tells it all
        if (entry.progress && moqui.mediaProgress.knows(wholeOf(entry))) send(entry, type, position, moved);
    };
    const hear = (given) => {
        const { id, kind, title, line, group } = state.current || {};
        const event = Object.assign({ item: { id, kind, title, line, group }, details: now.details, position: state.position, length: state.length, chapter: state.chapter, speed: state.speed, moved: false }, given);
        listeners.forEach((fn) => { try { fn(event); } catch (err) { console.error("What a page does with the player's progress failed", err); } });
    };

    // ---- progress to the path that an entry has for it ----

    // js/WebrootMediaProgress.js sends it, and knows the revision of each place
    const places = moqui.mediaProgress;
    let sentAt = 0, left = "";
    const send = (entry, event, position, moved) => {
        const isLeaving = event === "leave";
        if (isSignedOut || (event === "progress" && Date.now() - sentAt < TIMES.sendMs - 1000)) return;
        // a page that is closed is hidden first
        if (isLeaving && left === entry.key + "@" + Math.floor(position)) return;
        left = isLeaving ? entry.key + "@" + Math.floor(position) : "";
        sentAt = Date.now();
        const fraction = state.wholeLength > 0 ? clamp((state.wholePosition - state.position + position) / state.wholeLength, 0, 1) : "";
        places.send({ key: wholeOf(entry), path: entry.progress, parameters: entry.parameters, isEnd: event === "end", isLeaving, onAnswer: (json, params) => answered(wholeOf(entry), json, params),
            params: { id: entry.id, kind: entry.kind, event, position, length: state.length, fraction, speed: state.speed, groupId: entry.group ? entry.group.id : "", moved } });
    };
    // Not taken, as the person was elsewhere since: until they say which, this page's revision stays the old one
    const answered = (whole, { conflict, revision }, params) => {
        if (!conflict || isSignedOut || !state.current || wholeOf(state.current) !== whole) return;
        state.conflict = { id: String(conflict.id != null ? conflict.id : params.id), position: number(conflict.position), text: String(conflict.text || L("You were at another place on another device")), revision };
        hear({ type: "conflict", conflict: state.conflict });
    };

    // it sounded, and does not any more
    const leave = () => { if (now.isTold) { now.isTold = false; tell("pause"); } };
    const onHidden = () => { if (state.current && now.isTold) tell("leave"); places.flush(); keepPlace(); };

    // ---- the sleep timer ----

    // where the chapter ends that plays now, for a sleep timer that waits for it: a chapter of its own, as the next one has begun by the
    // time that a late event says so
    const findSleepEnd = () => {
        const next = state.chapters[state.chapter + 1];
        if (state.sleep && state.sleep.at === "chapter") state.sleep = { at: "chapter", end: next ? { part: next.part, at: next.at } : null };
    };
    // whether what such a timer waits for ends with the file that plays: a chapter may go on in the parts after it
    const endsWithFile = ({ at, end }) => {
        if (at === "track") return true;
        if (!end) return unitAt(state.index)[1] === state.index + 1;
        return end.part <= partHere() || (end.part === partHere() + 1 && end.at < 0.1);
    };
    // the seconds until it stops, or null
    media.sleepLeft = () => {
        const { sleep, position } = state;
        if (!sleep) return null;
        if (sleep.at === "time") return sleep.held != null ? sleep.held : Math.max(0, (sleep.until - Date.now()) / 1000);
        const { end } = sleep, isHere = !!end && end.part === partHere();
        if (isHere || endsWithFile(sleep)) return Math.max(0, ((isHere ? end.at : state.length) - position) / state.speed);
        const other = end && state.items[unitAt(state.index)[0] + end.part];
        return Math.max(0, ((other ? other.group.offset + end.at : state.wholeLength) - state.wholePosition) / state.speed);
    };
    const doSleep = (el) => {
        const sleep = state.sleep;
        if (!sleep || sleep.at === "track") return false;
        const left = media.sleepLeft();
        if (sleep.at === "chapter") {
            // one that ends with its file is stopped by that (advance)
            if (sleep.end && sleep.end.part === partHere() && left < 0.5 && !timers.nap) later("nap", left * 1000, () => { if (state.isPlaying && state.sleep === sleep) asleep(sleep.end.at); });
            return false;
        }
        feel(left <= LAST);
        if (left <= 0) {
            const [index, at] = placeInWhole(state.wholePosition - TIMES.sleepBack);
            if (isSpeech(state.current) && index !== state.index) { asleep(); const words = state.message; turnTo(index, at); say(words); tell("seek"); toSystem(); keepPlace(); }
            else asleep(isSpeech(state.current) ? at : null);
            return true;
        }
        el.volume = volumeNow();
        return false;
    };
    // the last minute of the timer, in which any button of the page, a headset or a lock screen, and a phone that is moved, ask for more
    const LAST = 60, MOVED = 3;
    const isLastMinute = () => state.isPlaying && !!state.sleep && state.sleep.at === "time" && media.sleepLeft() <= LAST;
    // by a button that does not pause; those that do: halt
    const pressed = () => { if (isLastMinute()) media.sleepMore(); };
    let felt = null;
    // by how much gravity comes from another side than at first, in m/s²
    const onMotion = ({ accelerationIncludingGravity: by }) => {
        if (!by || by.x == null) return;
        const at = [by.x, by.y, by.z];
        if (!felt) felt = at;
        else if (Math.hypot(...at.map((value, n) => value - felt[n])) > MOVED && isLastMinute()) { media.sleepMore(); feel(false); }
    };
    let isFeeling = false;
    const feel = (isOn) => {
        if (isOn === isFeeling) return;
        isFeeling = isOn;
        felt = null;
        if (isOn) root.addEventListener("devicemotion", onMotion); else root.removeEventListener("devicemotion", onMotion);
    };
    const asleep = (to) => {
        const { at, minutes } = state.sleep;
        state.sleep = null;
        if (to != null && now.el) { now.el.currentTime = to; setPosition(to); }
        halt("person");
        state.slept = { at, minutes };
        say(L("The sleep timer stopped it"));
    };

    // ---- the system's controls: a lock screen, a headset, the keys of a keyboard ----

    const host = () => (root.moquiDesktop && root.moquiDesktop.media) || null;
    const session = () => (host() ? null : root.navigator.mediaSession || null);
    const ACTIONS = {
        play: () => media.resume(), pause: () => media.pause(), stop: () => media.pause(),
        nexttrack: () => media.next(), previoustrack: () => media.previous(),
        seekbackward: (event) => media.skip(-((event && event.seekOffset) || media.skipSeconds())), seekforward: (event) => media.skip((event && event.seekOffset) || media.skipSeconds()),
        seekto: (event) => { const at = event && (event.seekTime != null ? event.seekTime : event.position); if (at != null) media.seek(Number(at)); }
    };
    let isHosted = false, shown = null;
    const toSystem = () => {
        const entry = state.current, app = host(), controls = session();
        const speed = state.speed;
        if (app) {
            if (!entry) { if (isHosted) { isHosted = false; app.stop(); } return; }
            if (!isHosted && !state.isPlaying) return;
            const info = { title: titleOf(entry), artist: lineOf(entry), artworkUrl: isPath(entry.artwork) ? entry.artwork : null, playing: state.isPlaying,
                position: state.wholePosition, duration: state.wholeLength || null, rate: speed, hasNext: canNext(), hasPrevious: true };
            const text = JSON.stringify(info);
            if (isHosted && text === shown) return;
            shown = text;
            Promise.resolve(isHosted ? app.update(info) : app.start(info)).catch((err) => console.warn("The app's media controls failed", err));
            isHosted = true;
            return;
        }
        if (!controls) return;
        if (!entry) {
            controls.metadata = null;
            controls.playbackState = "none";
            shown = null;
            Object.keys(ACTIONS).forEach((name) => { try { controls.setActionHandler(name, null); } catch (err) { /* not one of this browser's */ } });
            return;
        }
        const text = JSON.stringify([titleOf(entry), lineOf(entry), entry.artwork]);
        if (text !== shown && root.MediaMetadata) {
            if (!shown) Object.keys(ACTIONS).forEach((name) => { try { controls.setActionHandler(name, ACTIONS[name]); } catch (err) { /* not one of this browser's */ } });
            shown = text;
            controls.metadata = new root.MediaMetadata({ title: titleOf(entry), artist: lineOf(entry), artwork: entry.artwork ? [{ src: new URL(entry.artwork, root.location.href).href }] : [] });
        }
        controls.playbackState = state.isPlaying ? "playing" : "paused";
        if (controls.setPositionState && state.wholeLength) try { controls.setPositionState({ duration: state.wholeLength, playbackRate: speed, position: clamp(state.wholePosition, 0, state.wholeLength) }); } catch (err) { /* a length that is not known yet */ }
    };
    const canNext = () => (isSpeech(state.current) && state.chapter + 1 < state.chapters.length) || nextIndex(false) >= 0;
    media.canNext = canNext;
    const chapterEnd = () => { const next = state.chapters[state.chapter + 1]; return next ? next.start : state.wholeLength; };
    /** The seconds until all of it is over, and until its chapter is, at the speed of now; null for what is not known */
    media.timeLeft = () => {
        const leftTo = (end) => (state.wholeLength ? Math.max(0, end - state.wholePosition) / state.speed : null);
        return { whole: leftTo(state.wholeLength), chapter: state.chapter < 0 ? null : leftTo(chapterEnd()) };
    };

    // ---- what a page calls ----

    let order = null;
    const changed = () => { if (state.current) findChapters(); checkStandby(); toSystem(); keepList(); };
    // Another entry is the current one, not loaded yet
    const turnTo = (index, at = null, by = null) => {
        leave();
        settle();
        dropStandby();
        release(now.el);
        now.key = 0;
        now.details = null;
        state.status = "";
        state.message = "";
        arrival = by;
        show(index, at);
    };
    // The entry and the place in it of a place in the whole that plays. It leaves a file only past its edge, and goes by the lengths alone,
    // so not over a part of which none is known
    const placeInWhole = (seconds) => {
        const { group } = state.current, items = state.items, [from, to] = group ? unitAt(state.index) : [state.index, state.index + 1];
        let index = state.index, at = Math.max(0, Number(seconds) || 0) - (group ? group.offset : 0);
        const lengthOf = () => (index === state.index ? state.length : items[index].length);
        while (at < 0 && index > from && items[index - 1].length) { index--; at += items[index].length; }
        while (index + 1 < to && lengthOf() && at > lengthOf()) { at -= lengthOf(); index++; }
        return [index, clamp(at, 0, lengthOf() || Infinity)];
    };
    // A seek is told once it is known what it is a change of
    const tellSeek = (moved) => {
        if (places.knows(wholeOf(state.current))) tell("seek", { moved });
        else arrival = Object.assign({}, arrival, { isSeek: true, moved: moved || !!(arrival && arrival.moved) });
    };
    // To a place of an entry, another one or that which plays, by the person or not
    const seekIn = (index, seconds, moved = true) => {
        const isHere = index === state.index;
        never("swap", "nap");
        if (!isHere) { failures = 0; open(index, { at: Math.max(0, seconds), by: { isSeek: true, moved } }); return; }
        const at = clamp(seconds, 0, state.length || Infinity);
        if (state.status === "ended") state.status = "";
        wanted = at;
        setPosition(at);
        if (now.key === state.current.key) { if (now.el.readyState > 0) now.el.currentTime = at; else now.at = at; }
        if (now.isPast) { now.isPast = false; now.at = null; }
        findChapter();
        findSleepEnd();
        tellSeek(moved);
        toSystem();
        keepPlace();
    };
    const drop = (keys) => {
        const gone = new Set(keys), at = state.current ? state.current.key : 0, isLeft = (entry) => !gone.has(entry.key);
        // the place of what comes after those that go
        const after = state.items.slice(0, state.index).filter(isLeft).length;
        state.items = state.items.filter(isLeft);
        if (order) order = order.filter((key) => !gone.has(key));
        const index = state.items.findIndex((entry) => entry.key === at);
        if (index >= 0) { state.index = index; changed(); return; }
        if (!state.items.length) { media.clear(); return; }
        const wasPlaying = state.isPlaying && after < state.items.length;
        if (!wasPlaying) { stopHere(); dropClaim(); }
        turnTo(landing(Math.min(after, state.items.length - 1)), null, { isWhole: true });
        if (wasPlaying) open(state.index, { at: here(), by: arrival });
        changed();
    };
    const clearAll = () => {
        settle();
        stopHere();
        dropClaim();
        dropStandby();
        now.key = 0;
        arrival = null;
        if (els) els.audio.concat(els.video).forEach(release);
        order = null;
        failures = 0;
        const kept = new Set(aside ? aside.items : []);
        setAside(null);
        state.items.filter((entry) => !kept.has(entry)).forEach((entry) => places.unknown(wholeOf(entry)));
        lastParts.clear();
        dropTracks();
        Object.assign(state, { items: [], index: -1, current: null, status: "", message: "", pausedBy: "", position: 0, length: 0, wholePosition: 0, wholeLength: 0, conflict: null, speed: 1, chapters: [], chapter: -1, isShuffled: false, sleep: null, slept: null, on: false, isQueueShown: false });
        placeVideo();
        toSystem();
    };

    // ---- a queue that is set aside ----

    // Music, while a book or a film plays, or the book that a film was played over, as it was: { items, index, at, order, isShuffled, repeat, lasts }. There is
    // one at the most, and what is set aside for it is that which played just before
    let aside = null;
    const rankOf = (entry) => KINDS.indexOf(entry.kind);
    const setAside = (queue) => { aside = queue; state.aside = queue ? queue.items[queue.index].kind : ""; };
    // The queue as it is now, of which the current one was left
    const queueNow = () => {
        const isOver = state.status === "ended", index = isOver ? 0 : state.index;
        return { items: state.items, index, at: isOver ? null : here(), order, isShuffled: state.isShuffled, repeat: state.repeat, lasts: new Map(lastParts) };
    };
    // It is there again in the place of what ended or is closed, and stays paused. False when there is none
    const bringBack = () => {
        const queue = aside;
        if (!queue) return false;
        const words = state.status === "ended" ? state.message : "";
        clearAll();
        ({ order } = queue);
        queue.lasts.forEach((key, first) => lastParts.set(first, key));
        Object.assign(state, { items: queue.items, isShuffled: queue.isShuffled, repeat: queue.repeat, on: true });
        tries = freshTries();
        arrival = { isWhole: queue.at == null };
        show(queue.index, queue.at);
        say(words);
        toSystem();
        keepList();
        look(state.current);
        return true;
    };
    // A film that a page shows is over there until the page gives it back, as the page asks what comes after it
    const bringBackAtEnd = () => { if (!state.isVideoTaken) bringBack(); };
    // Of the current one, paused, what its source says: its picture and line, and whether it is still theirs. One that is not is taken out
    const look = async (entry) => {
        try {
            const details = await ask(entry);
            if (!state.items.includes(entry)) return;
            const known = describe(entry, details), whole = wholeOf(entry);
            if (entry.group) { lay(state.items.indexOf(known)); setLength(state.current.length); setPosition(state.position); }
            if (state.current.key !== entry.key || state.isPlaying) return;
            if (here() == null) setPosition(startOf(known, details));
            if (!places.knows(whole)) places.known(whole, details.revision);
        } catch (err) { if (err && err.status === 404 && state.items.includes(entry) && !state.isPlaying) drop([entry.key]); }
    };

    // Play another entry of the queue
    const goTo = (index, by = null) => {
        failures = 0;
        if (state.isPlaying) { open(index, { by }); return; }
        turnTo(index, null, by);
        go();
    };

    Object.assign(media, {
        /** A new queue, played from start (an id or a place in items). With no items: what is there goes on. */
        play(options = {}) {
            if (!options.items) return go();
            // within the press, which lets a browser of Apple play these elements from here on
            const all = elements();
            all.audio.concat(all.video).forEach((el) => { if (!el.hasAttribute("src")) el.load(); });
            const items = entriesOf(options.items, options);
            if (!items.length) return false;
            const { start } = options, at = placeOf(options.position), text = String(start);
            let index = typeof start === "number" ? clamp(start, 0, items.length - 1) : items.findIndex((entry) => entry.id === text);
            // a group's id is all of it, as is no start
            const isWhole = index < 0;
            if (isWhole) index = Math.max(0, items.findIndex((entry) => !!entry.group && entry.group.id === text));
            // an entry of the queue that is here already
            const old = order ? order.map((key) => state.items.find((entry) => entry.key === key)) : state.items;
            const isHere = old.length === items.length && old.every((entry, n) => ["id", "kind", "source", "progress"].every((name) => entry[name] === items[n][name]) && JSON.stringify(entry.parameters) === JSON.stringify(items[n].parameters));
            if (isHere && start !== undefined && at == null && !options.shuffle) {
                if (options.repeat) media.setRepeat(options.repeat);
                const place = state.items.indexOf(old[index]);
                if (isWhole) media.jumpGroup(place); else media.jump(place);
                return state.isPlaying;
            }
            leave();
            // a book or a film over what is less than it sets that aside. What was aside already stays there under another one of its own kind
            const queue = state.items.length ? queueNow() : null, rank = rankOf(items[index]), isAbove = !!queue && rank > rankOf(state.current);
            leaveAt();
            if (isAbove) setAside(queue); else if (aside && rankOf(aside.items[aside.index]) >= rank) setAside(null);
            // a book or a film that was here before keeps its place, and the speed that the person gave it
            const last = new Set(state.items.filter((entry) => lastParts.get(firstKey(entry)) === entry.key && !(overKey === entry.key)).map((entry) => entry.id));
            items.filter(isSpeech).forEach((entry) => {
                const known = old.filter((one) => one.id === entry.id && one.kind === entry.kind && wholeOf(one) === wholeOf(entry)), one = known.includes(state.current) ? state.current : known.find((each) => each.isBegun) || known[0];
                if (!one) return;
                if (one.isBegun) Object.assign(entry, { isBegun: true, at: one.at });
                if (one.isSpeedByHand) Object.assign(entry, { speed: one.speed, isSpeedByHand: true });
            });
            order = null;
            failures = 0;
            tries = freshTries();
            if (options.repeat) state.repeat = options.repeat; else if (isAbove) state.repeat = "off";
            lastParts.clear();
            Object.assign(state, { items, isShuffled: false, sleep: null, slept: null, on: true, isPlaying: false });
            layAll();
            items.forEach((entry) => { if (entry.group && last.has(entry.id)) lastParts.set(firstKey(entry), entry.key); });
            turnTo(isWhole && at == null ? landing(index) : index, at, { isWhole, moved: at != null });
            if (options.shuffle) media.shuffle(true);
            const isPlaying = go();
            keepList();
            return isPlaying;
        },
        /** Add to the end, or with next after what plays. With an empty queue it is only shown, and play() starts it. */
        add(given, options = {}) {
            const items = entriesOf(Array.isArray(given) ? given : [given], options);
            if (!items.length) return 0;
            // songs for the music that is set aside, and not to follow the book or the film by themselves
            if (aside && rankOf(aside.items[0]) === 0 && isSpeech(state.current) && !items.some(isSpeech)) {
                const all = aside.items, at = options.next ? aside.index + 1 : all.length, keys = items.map((entry) => entry.key);
                if (aside.order) aside.order.splice(options.next ? aside.order.indexOf(all[aside.index].key) + 1 : aside.order.length, 0, ...keys);
                aside.items = all.slice(0, at).concat(items, all.slice(at));
                keepList();
                return items.length;
            }
            const isFirst = !state.items.length, after = options.next && !isFirst ? unitAt(state.index)[1] : state.items.length;
            if (order) {
                const at = options.next && !isFirst ? order.indexOf(state.items[after - 1].key) + 1 : order.length;
                order.splice(at, 0, ...items.map((entry) => entry.key));
            }
            state.items = state.items.slice(0, after).concat(items, state.items.slice(after));
            layAll();
            if (isFirst) { state.on = true; isOwner = true; tries = freshTries(); arrival = { isWhole: true }; show(0, null); }
            else if (state.current.group) { setLength(state.length); setPosition(state.position); }
            changed();
            return items.length;
        },
        resume() { pressed(); return go(); },
        pause() { if (state.isPlaying) halt("person"); else if (claim) { dropClaim(); state.pausedBy = ""; state.message = ""; } },
        toggle() { if (state.isPlaying) media.pause(); else media.resume(); },
        /** Play a group of the queue, by the place of its first entry: from the part that was the last to play here */
        jumpGroup(index) {
            if (!state.items[index]) return;
            const at = landing(index);
            if (at !== state.index) goTo(at, { isWhole: true }); else if (!state.isPlaying || state.status === "failed") go();
        },
        /** To an entry of the queue, by its place, and play it; the current one goes on where it is */
        jump(index) {
            if (!state.items[index]) return;
            if (index !== state.index) { goTo(index); return; }
            if (state.status === "ended") turnTo(index, 0);
            if (!state.isPlaying || state.status === "failed") go();
        },
        next() {
            if (!state.current) return;
            pressed();
            if (isSpeech(state.current) && state.chapter + 1 < state.chapters.length) { media.toChapter(state.chapter + 1); return; }
            const next = nextIndex(false);
            if (next < 0) return;
            if (next === state.index || isSameUnit(state.index, next)) seekIn(next, 0); else { failures = 0; open(landing(next), { by: { isWhole: true } }); }
        },
        previous() {
            if (!state.current) return;
            pressed();
            const chapter = isSpeech(state.current) ? state.chapters[state.chapter] : null, isHere = !!chapter && chapter.part === partHere();
            if ((isHere ? state.position - chapter.at : chapter ? Math.max(state.position, state.wholePosition - chapter.start) : state.position) > TIMES.previous) {
                if (chapter) media.toChapter(state.chapter); else seekIn(state.index, 0);
                return;
            }
            if (chapter && state.chapter > 0) {
                const last = state.chapters[state.chapter - 1], index = unitAt(state.index)[0] + last.part;
                if (last.areTold) { media.toChapter(state.chapter - 1); return; }
                // the last chapter of the part before, which its source has still to say
                failures = 0;
                state.items[index].isBegun = false;
                open(index, { by: { isSeek: true, moved: true, isLastChapter: true } });
                return;
            }
            const before = state.index > 0 ? state.index - 1 : state.repeat === "all" ? state.items.length - 1 : state.index;
            if (before === state.index || !isSpeech(state.items[before]) || isSameUnit(state.index, before)) { seekIn(before, 0); return; }
            // another book or film
            failures = 0;
            open(landing(before), { by: { isWhole: true } });
        },
        /** To the beginning of a chapter, by its place in state.chapters */
        toChapter(number) { const chapter = state.chapters[number]; if (!chapter) return; pressed(); seekIn(unitAt(state.index)[0] + chapter.part, chapter.at); },
        /** Keep a bookmark at this place, by the path that the entry has for it; sent later when there is no connection. False for one without it */
        bookmark() {
            const entry = state.current;
            if (!entry || !entry.bookmark || isSignedOut) return false;
            const { device, at } = places.device(), chapter = state.chapters[state.chapter], fraction = state.wholeLength > 0 ? clamp(state.wholePosition / state.wholeLength, 0, 1) : "";
            // clientRef is this bookmark's own, so that one which is sent twice is one
            const clientRef = device + "-" + at, { id, kind, title, line, group } = entry, { position } = state;
            places.send({ key: "b:" + clientRef, path: entry.bookmark, parameters: entry.parameters, isEnd: true, onAnswer: () => hear({ type: "bookmark", item: { id, kind, title, line, group }, position }), onRefused: () => brief(L("The bookmark could not be kept")),
                params: { id: entry.id, kind: entry.kind, groupId: entry.group ? entry.group.id : "", position: state.position, fraction, chapter: (chapter && chapter.title) || "", clientRef } });
            brief(L("Bookmark at {at}", { at: media.timeText(state.wholePosition) }));
            return true;
        },
        /** To a place in what plays, of a group in all of it */
        seek(seconds) { if (!state.current) return; pressed(); seekIn(...placeInWhole(seconds)); },
        /** To a place in the file of an entry of the queue, as an event or a bookmark has it. False when it is not in the queue */
        seekEntry(id, position, moved = true) {
            // of two copies that which plays
            const [from, to] = state.current ? unitAt(state.index) : [0, 0], isIt = (entry) => entry.id === String(id);
            const near = state.items.slice(from, to).findIndex(isIt), index = near >= 0 ? from + near : state.items.findIndex(isIt);
            if (index >= 0) seekIn(index, number(position), moved);
            return index >= 0;
        },
        skip(by) { media.seek(state.wholePosition + by); },
        /** The answer to state.conflict: go to the other device's place, or stay here, which is the one from then on */
        settleConflict(isGoing) {
            const conflict = state.conflict;
            if (!conflict) return;
            state.conflict = null;
            places.settle(wholeOf(state.current), conflict.revision);
            if (!isGoing) tellSeek(true);
            else media.seekEntry(conflict.id, conflict.position, false);
        },
        /** how far back and forward go: 30 seconds of a book, 10 of the rest */
        skipSeconds: () => (state.current && state.current.kind === "book" ? 30 : 10),
        /** Of the book or film that plays, all its parts; music has none */
        setSpeed(speed) {
            if (!isSpeech(state.current)) return;
            noteSpeed(state.index, speedIn(speed) || 1, true);
            state.speed = speedOf(state.current);
            if (now.el) tune(now.el);
            if (standby) dropStandby();
            tell("speed");
            toSystem();
            keepList();
        },
        setVolume(volume, isMuted = false) {
            pressed();
            state.volume = clamp(Number(volume) || 0, 0, 1);
            state.isMuted = !!isMuted;
            if (els) els.audio.concat(els.video).forEach((el) => { el.volume = volumeNow(); el.muted = state.isMuted; });
            try { root.localStorage.setItem(VOLUME_KEY, String(state.volume)); } catch (err) { /* no storage */ }
        },
        /** "off", "all" or "one" */
        setRepeat(repeat) { state.repeat = ["all", "one"].includes(repeat) ? repeat : "off"; changed(); },
        /** Mix what comes after the current one, or have the order of before again. A book or a film is never mixed. */
        shuffle(isOn) {
            if (!state.current || isOn === state.isShuffled) return;
            if (isOn) {
                if (state.items.some(isSpeech)) return;
                order = state.items.map((entry) => entry.key);
                // a group stays together
                const all = units().map((unit) => state.items.slice(...unit));
                const first = all.find((unit) => unit.includes(state.current)), rest = all.filter((unit) => unit !== first);
                for (let i = rest.length - 1; i > 0; i--) { const j = Math.floor(root.Math.random() * (i + 1)); [rest[i], rest[j]] = [rest[j], rest[i]]; }
                state.items = first.concat(...rest);
            } else {
                const places = new Map(order.map((key, at) => [key, at]));
                state.items = state.items.slice().sort((a, b) => places.get(a.key) - places.get(b.key));
                order = null;
            }
            state.isShuffled = isOn;
            state.index = state.items.indexOf(state.current);
            changed();
        },
        /** The entry at a place to that of another, each with all of its group */
        move(from, to) {
            if (!state.items[from] || !state.items.length) return;
            const items = state.items.slice(), [first, end] = unitAt(from), [before, after] = unitAt(clamp(to, 0, items.length - 1));
            if (first === before) return;
            const moved = items.splice(first, end - first);
            items.splice(first < before ? after - moved.length : before, 0, ...moved);
            state.items = items;
            state.index = items.indexOf(state.current);
            changed();
        },
        /** Take the entry at a place out, with all of its group */
        remove(index) { if (state.items[index]) drop(state.items.slice(...unitAt(index)).map((entry) => entry.key)); },
        /** The player ends, and nothing of it is kept. Where a queue is set aside for this one, that is there again, paused */
        clear() { places.free(); leave(); if (bringBack()) return; clearAll(); forget(); },
        /** {minutes}, {at: "chapter"} or {at: "track"}, or null for none */
        setSleep(given) {
            state.sleep = !given ? null : given.minutes ? { at: "time", minutes: given.minutes, until: Date.now() + given.minutes * 60000, held: state.isPlaying ? null : given.minutes * 60 } : { at: given.at === "chapter" ? "chapter" : "track" };
            findSleepEnd();
            never("nap");
            feel(false);
            state.slept = null;
            if (state.sleep && state.sleep.at === "track") dropStandby();
            if (now.el) now.el.volume = volumeNow();
        },
        /** Minutes more on a sleep timer that counts them */
        sleepMore(minutes = 5) { if (state.sleep && state.sleep.at === "time") { const left = media.sleepLeft() + minutes * 60; state.sleep = Object.assign({}, state.sleep, state.sleep.held != null ? { held: left } : { until: Date.now() + left * 1000 }); if (now.el) now.el.volume = volumeNow(); } },
        /** Go on after the sleep timer stopped it, with the same timer once more */
        sleepAgain() { const { slept } = state; if (slept && go()) media.setSleep(slept.minutes ? { minutes: slept.minutes } : { at: slept.at }); },
        /** Play that one of the versions of the film (state.versions), from where it is; it is made for this browser when it does not play here. */
        setVersion(index) {
            const entry = state.current;
            if (!entry || !state.versions[index]) return;
            const at = here();
            replace(entry.key, Object.assign({}, entry, { version: index, unplayed: [] }));
            open(state.index, { at, isAgain: true });
        },
        /** Show the video in an element of a page. Answers what gives it back to the bar, small, where it goes on; with {pause: true} it stops. */
        showVideo(box) {
            elements();
            boxes.page = box;
            placeVideo();
            return ({ pause = false } = {}) => {
                if (boxes.page !== box) return;
                if (pause && state.current && state.current.kind === "video") media.pause();
                boxes.page = null;
                dropTracks();
                placeVideo();
                if (state.status === "ended" && state.current && state.current.kind === "video") bringBack();
            };
        },
        /** The <video> itself, for full screen, picture in picture and its text tracks */
        videoElement: () => elements().video,
        timeText(seconds) {
            const all = Math.max(0, Math.floor(Number(seconds) || 0)), two = (value) => String(value).padStart(2, "0");
            return all >= 3600 ? Math.floor(all / 3600) + ":" + two(Math.floor(all / 60) % 60) + ":" + two(all % 60) : Math.floor(all / 60) + ":" + two(all % 60);
        }
    });

    // ---- kept over a reload, for this account in this browser ----

    const VOLUME_KEY = "moqui.mediaVolume";
    const keyOf = (name) => moqui.scopedKey("moqui.media." + media.account + name);
    // whether what is kept is this tab's to write: the one that played last
    let isOwner = false, isSignedOut = false, keptFrom = 0;
    // Not once the person signed out or somebody else signed in, in any tab. Nor in an app, whose pages of all servers share one storage: another
    // server's could write a queue there whose paths this account would then ask
    const mayKeep = () => !!media.account && isOwner && !isSignedOut && moqui.keepsUnsent();
    const keep = (name, text) => {
        try {
            if (text) root.localStorage.setItem(keyOf(name), text); else root.localStorage.removeItem(keyOf(name));
        } catch (err) { /* no storage, or full: nothing is kept */ }
    };
    // A queue, or the part of a long one that is near its place, as it is kept; null for one that an address alone cannot say
    const packed = ({ items: all, index, order: mixed, repeat }) => {
        const from = Math.max(0, index - 50), items = all.slice(from, from + KEPT_MOST);
        if (!items.length || !items.every((entry) => isPath(entry.source))) return null;
        const at = mixed && from === 0 && items.length === all.length ? new Map(mixed.map((key, n) => [key, n])) : null;
        return { from, order: at ? items.map((entry) => at.get(entry.key)) : null, repeat, items: items.map(({ id, kind, title, length, group, chapters, areTold, source, progress, page, bookmark, parameters, speed, isSpeedByHand }) =>
            ({ id, kind, title, length, group, chapters: group && areTold ? chapters : undefined, source, progress, page, bookmark, parameters, speed, isSpeedByHand })) };
    };
    // and as it is here again, with the place that it had: { items, index, isIt, order, isShuffled, repeat }, isIt when that is still of the same entry
    const unpacked = (kept, place) => {
        const items = entriesOf(kept.items, {}).filter((entry) => isPath(entry.source));
        if (!items.length) return null;
        const index = clamp((Number(place.index) || 0) - (Number(kept.from) || 0), 0, items.length - 1), isIt = items[index].id === String(place.id);
        const mixed = Array.isArray(kept.order) && kept.order.length === items.length ? items.map((entry, at) => [Number(kept.order[at]), entry.key]).sort((a, b) => a[0] - b[0]).map((one) => one[1]) : null;
        if (isIt && place.revision != null) places.known(wholeOf(items[index]), place.revision);
        return { items, index, isIt, order: mixed, isShuffled: !!mixed, repeat: ["all", "one"].includes(kept.repeat) ? kept.repeat : "off" };
    };
    let keptTurn = 0;
    const keepList = () => { if (!timers.keep) later("keep", 200, writeList); };
    // the list, sealed as drafts are, since a title says something of the person
    const writeList = async () => {
        if (!mayKeep()) return;
        const mine = ++keptTurn, account = media.account;
        const list = packed({ items: state.items, index: state.index, order, repeat: state.repeat }), under = aside && packed(aside);
        if (!list) { forget(); return; }
        if (under) Object.assign(under, { index: aside.index, id: aside.items[aside.index].id, position: aside.at, revision: places.revisionOf(wholeOf(aside.items[aside.index])) });
        const { from } = list, text = JSON.stringify(Object.assign(list, under ? { aside: under } : {}));
        let sealed = null;
        try { sealed = await moqui.sealUnsent(text); } catch (err) { return; }
        // cleared, changed or signed out while it was sealed
        if (mine !== keptTurn || account !== media.account || !mayKeep()) return;
        keptFrom = from;
        keep("", sealed);
        keepPlace();
    };
    const keepPlace = () => {
        if (!mayKeep() || !state.current || !isPath(state.current.source)) return;
        // near the end of the part of a long queue that is kept
        if (state.index < keptFrom || state.index - keptFrom > KEPT_MOST - 100) keepList();
        const at = here(), revision = places.revisionOf(wholeOf(state.current));
        keep(".place", JSON.stringify({ id: state.current.id, index: state.index, position: at == null ? null : Math.floor(at), revision }));
    };
    const forget = () => { never("keep"); keptTurn++; if (mayKeep()) { keep("", null); keep(".place", null); } };
    const read = async () => {
        const text = root.localStorage.getItem(keyOf(""));
        try { return text ? [JSON.parse(await moqui.openUnsent(text)), JSON.parse(root.localStorage.getItem(keyOf(".place"))) || {}] : []; } catch (err) {
            // it will never open: its key is gone, or it is no list
            const isLost = err && (err.notThisKey || err instanceof SyntaxError);
            if (isLost && moqui.keepsUnsent() && root.localStorage.getItem(keyOf("")) === text) { keep("", null); keep(".place", null); }
            return [];
        }
    };
    /** Show, paused, what this account had here before the page was loaded, unless another tab has it */
    media.restore = async () => {
        const account = media.account;
        if (!moqui.keepsUnsent()) return;
        const [kept, place] = await read();
        if (!kept || !Array.isArray(kept.items) || state.items.length || (await askTabs()) || state.items.length || account !== media.account || !moqui.keepsUnsent()) return;
        const queue = unpacked(kept, place), under = kept.aside && Array.isArray(kept.aside.items) ? unpacked(kept.aside, kept.aside) : null;
        if (!queue) return;
        const { items, index, isIt, isShuffled, repeat } = queue;
        ({ order } = queue);
        Object.assign(state, { items, isShuffled, repeat, on: true });
        isOwner = true;
        tries = freshTries();
        layAll();
        // the lengths of its parts were laid as it was kept
        if (under) setAside(Object.assign(under, { at: under.isIt ? placeOf(kept.aside.position) : null, lasts: new Map() }));
        arrival = { isWhole: !isIt };
        show(index, isIt ? placeOf(place.position) : null);
        keepList();
        await look(state.current);
    };

    // ---- the account's other tabs ----

    const channel = root.BroadcastChannel ? new root.BroadcastChannel(moqui.scopedKey("moqui.media")) : null;
    let heard = null;
    const tellTabs = (message) => { if (channel && media.account) channel.postMessage(Object.assign({ account: media.account }, message)); };
    const askTabs = async () => {
        if (!channel) return false;
        let isThere = false;
        heard = () => { isThere = true; };
        tellTabs({ asks: true });
        await new Promise((resolve) => root.setTimeout(resolve, 200));
        heard = null;
        return isThere;
    };
    if (channel) channel.onmessage = ({ data }) => {
        if (!data || !media.account || data.account !== media.account) return;
        if (data.asks) { if (state.items.length) tellTabs({ has: true }); }
        else if (data.isOut) { isSignedOut = true; places.stop(); signOut(); }
        else if (data.has) { if (heard) heard(); }
        else if (data.paused) {
            // a word for a moment, once this one is heard
            later("word", 300, () => brief(L("What played in your other tab is paused")));
        }
        else if (data.plays && state.items.length) {
            // moqui.sound paused it here, before or after this message
            const wasPlaying = state.isPlaying || ["music", "video"].includes(state.pausedBy);
            if (state.isPlaying) halt("music");
            isOwner = false;
            if (wasPlaying) { state.pausedBy = "tab"; say(L("Your other tab plays now")); tellTabs({ paused: true }); }
        }
    };

    if (root.addEventListener) {
        root.document.addEventListener("visibilitychange", () => { if (root.document.hidden) onHidden(); else if (timers.retry) again(); });
        root.addEventListener("pagehide", () => { onHidden(); if (timers.keep) writeList(); });
        root.addEventListener("online", () => { if (timers.retry) again(); });
        // the media keys of a keyboard where the browser gives them to nobody else
        const KEYS = { MediaPlayPause: "toggle", MediaTrackNext: "next", MediaTrackPrevious: "previous", MediaStop: "pause" };
        if (!root.navigator.mediaSession && !host()) root.addEventListener("keydown", (event) => { if (state.on && KEYS[event.key]) { event.preventDefault(); media[KEYS[event.key]](); } });
    }
    if (host() && host().on) host().on((event) => { if (!state.on) return; if (ACTIONS[event.action]) ACTIONS[event.action](event); else if (event.action === "audio-output-lost") media.pause(); });
    try { const volume = root.localStorage.getItem(VOLUME_KEY); if (volume !== null) state.volume = clamp(Number(volume) || 0, 0, 1); } catch (err) { /* no storage */ }
    // a sign-out, in this tab or another: moqui.media of every page removes what is kept
    const signOut = () => { leave(); places.flush(); isSignedOut = true; never("keep"); clearAll(); };
    moqui.beforeLogoutHooks = moqui.beforeLogoutHooks || new Set();
    moqui.beforeLogoutHooks.add(signOut);

    // The style sheet, before the bar measures itself
    let styled = null;
    media.styled = () => styled || (styled = new Promise((resolve) => {
        moqui.loadStylesheet("/css/WebrootMediaPlayer.css");
        const link = Array.from(root.document.querySelectorAll("link[href]")).find((one) => one.getAttribute("href").includes("/css/WebrootMediaPlayer.css"));
        if (!link || link.sheet) { resolve(media); return; }
        ["load", "error"].forEach((type) => link.addEventListener(type, () => resolve(media), { once: true }));
        root.setTimeout(() => resolve(media), 3000);
    }));

    // ---- the components (render functions: the page may have no template compiler) ----

    const h = (...args) => root.Vue.h(...args);
    const part = (name) => root.Vue.resolveComponent(name);
    const icon = (name, className) => h("i", { class: ["q-icon material-symbols-outlined", className], "aria-hidden": "true" }, name);
    const button = (name, text, run, more) => h(part("q-btn"), Object.assign({ flat: true, round: true, icon: "sym_o_" + name, "aria-label": text, title: text, onClick: run }, more));
    const closing = (node) => root.Vue.withDirectives(node, [[root.Vue.resolveDirective("close-popup")]]);
    const choice = (key, text, isChosen, run) => closing(h(part("q-item"), { key, clickable: true, dense: true, role: "menuitemradio", "aria-checked": String(isChosen), active: isChosen, onClick: run },
        { default: () => [h(part("q-item-section"), null, { default: () => text })] }));
    const menu = (rows) => h(part("q-menu"), null, { default: () => h(part("q-list"), { role: "menu", style: { minWidth: "140px" } }, { default: rows }) });
    const speedText = (speed) => new Intl.NumberFormat(String((moqui.config && moqui.config.locale) || root.document.documentElement.lang || "en").replace(/_/g, "-")).format(speed) + "×";
    const minutesText = (count) => (count === 1 ? L("1 minute") : L("{count} minutes", { count }));

    // where it is, and the way to another place. What reads the position is drawn four times a second, so it is a component alone
    const Place = {
        name: "mMediaPlace",
        data: () => ({ s: state, dragged: null }),
        methods: {
            onKeydown(event) {
                const by = { ArrowLeft: -5, ArrowDown: -5, ArrowRight: 5, ArrowUp: 5, PageDown: -30, PageUp: 30 }[event.key];
                if (!by || event.altKey || event.ctrlKey || event.metaKey) return;
                event.preventDefault();
                media.skip(by);
            }
        },
        render() {
            const s = this.s, at = this.dragged != null ? this.dragged : s.wholePosition, length = s.wholeLength, all = Math.max(length, at), chapter = s.chapters[s.chapter];
            const words = L("{at} of {length}", { at: media.timeText(at), length: length ? media.timeText(length) : "?" });
            // sound runs from the left to the right in every language
            return h("div", { class: "m-media-place", dir: "ltr" }, [
                h("span", { "aria-hidden": "true" }, media.timeText(at)),
                h("input", { type: "range", min: 0, max: Math.max(1, all), step: "any", value: at, disabled: !length, "aria-label": L("Position##Time"), "aria-valuetext": (chapter && chapter.title ? chapter.title + ", " : "") + words,
                    style: { "--m-media-share": (all ? at / all * 100 : 0) + "%" }, "data-media-seek": "", onKeydown: this.onKeydown,
                    onInput: (event) => { this.dragged = Number(event.target.value); }, onChange: (event) => { this.dragged = null; media.seek(Number(event.target.value)); } }),
                h("span", { "aria-hidden": "true" }, length ? media.timeText(length) : "–:––")
            ]);
        }
    };
    // what is left of the chapter and of the book, at the speed of now
    const Left = {
        name: "mMediaLeft",
        render() {
            const { whole, chapter } = media.timeLeft(), hasMore = state.chapters.length > 1;
            if (whole == null || !state.current || state.current.kind !== "book") return null;
            return h("div", { class: "m-media-left", "data-media-left": "" }, [hasMore && chapter != null ? h("span", null, L("{time} left in the chapter", { time: media.timeText(chapter) })) : null, h("span", null, L("{time} left in the book", { time: media.timeText(whole) }))]);
        }
    };
    const Line = { name: "mMediaLine", render: () => h("div", { class: "m-media-progress", "aria-hidden": "true", dir: "ltr" }, [h("div", { style: { width: (state.wholeLength ? clamp(state.wholePosition / state.wholeLength, 0, 1) * 100 : 0) + "%" } })]) };
    const Sleep = {
        name: "mMediaSleep",
        render() {
            const sleep = state.sleep, left = sleep ? media.sleepLeft() : null, isLast = !!sleep && sleep.at === "time" && left <= 60;
            const isAt = (at) => !!sleep && sleep.at === at, text = !sleep ? "" : sleep.at === "time" ? (left > 60 ? L("{count} min", { count: Math.ceil(left / 60) }) : media.timeText(Math.ceil(left))) : sleep.at === "chapter" ? L("Chapter") : L("Track##Music");
            return h("div", { class: "row no-wrap items-center" }, [
                state.slept ? h(part("q-btn"), { flat: true, dense: true, noCaps: true, color: "primary", noWrap: true, "data-media-sleep-again": "", onClick: () => media.sleepAgain(),
                    label: state.slept.minutes ? L("Once more: {time}", { time: minutesText(state.slept.minutes) }) : state.slept.at === "chapter" ? L("One more chapter") : L("One more") }) : null,
                isLast ? h(part("q-btn"), { flat: true, dense: true, noCaps: true, color: "primary", noWrap: true, label: L("5 more minutes"), "data-media-sleep-more": "", onClick: () => media.sleepMore(5) }) : null,
                h(part("q-btn"), { flat: true, dense: true, noCaps: true, round: !sleep, icon: "sym_o_bedtime", label: text || undefined, color: sleep ? "primary" : undefined, "aria-label": L("Sleep timer") + (text ? ": " + text : ""), title: L("Sleep timer"), "aria-haspopup": "menu", "data-media-sleep": "" },
                    { default: () => menu(() => [choice("off", L("Off"), !sleep, () => media.setSleep(null))].concat([5, 15, 30, 60].map((minutes) => choice(minutes, minutesText(minutes), false, () => media.setSleep({ minutes }))),
                        state.chapters.length ? [choice("chapter", L("End of the chapter"), isAt("chapter"), () => media.setSleep({ at: "chapter" }))] : [], [choice("track", state.current && state.current.group ? L("At the end of this part") : L("At the end of this one"), isAt("track"), () => media.setSleep({ at: "track" }))])) })
            ]);
        }
    };
    const endText = () => (state.aside === "music" ? L("Close, and back to your music") : state.aside ? L("Close, and back to your book") : L("End the player"));
    const drawPlay = (more) => {
        const isBusy = state.isPlaying && ["loading", "preparing", "waiting"].includes(state.status);
        return button(state.isPlaying ? "pause" : "play_arrow", state.isPlaying ? L("Pause") : ["call", "voice", "ring", "tab"].includes(state.pausedBy) ? L("Go on") : L("Play"), () => media.toggle(),
            Object.assign({ class: ["m-media-play", isBusy ? "is-busy" : ""], flat: false, unelevated: true, color: "primary", "data-media-play": state.isPlaying ? "playing" : "paused", "aria-busy": isBusy ? "true" : undefined }, more));
    };
    const drawTransport = () => {
        const isByChapters = isSpeech(state.current) && state.chapters.length, by = media.skipSeconds();
        return h("div", { class: "m-media-transport", dir: "ltr" }, [
            button("skip_previous", isByChapters ? L("Previous chapter") : L("Previous##Item"), () => media.previous(), { "data-media-previous": "" }),
            isSpeech(state.current) ? button(by === 30 ? "replay_30" : "replay_10", L("Back {count} seconds", { count: by }), () => media.skip(-by), { "data-media-back": "" }) : null,
            drawPlay(),
            isSpeech(state.current) ? button(by === 30 ? "forward_30" : "forward_10", L("Forward {count} seconds", { count: by }), () => media.skip(by), { "data-media-forward": "" }) : null,
            button("skip_next", isByChapters ? L("Next chapter") : L("Next##Item"), () => media.next(), { disable: !media.canNext(), "data-media-next": "" })
        ]);
    };
    const drawOrder = () => {
        const s = state, repeats = { off: L("Repeat is off"), all: L("Repeats all"), one: L("Repeats this one") };
        return [
            s.items.some(isSpeech) && !s.isShuffled ? null : button("shuffle", s.isShuffled ? L("Back to the order of before") : L("Mix the order"), () => media.shuffle(!s.isShuffled), { "aria-pressed": String(s.isShuffled), color: s.isShuffled ? "primary" : undefined, "data-media-shuffle": "" }),
            button(s.repeat === "one" ? "repeat_one" : "repeat", repeats[s.repeat], () => media.setRepeat({ off: "all", all: "one", one: "off" }[s.repeat]), { color: s.repeat === "off" ? undefined : "primary", "data-media-repeat": s.repeat })
        ];
    };
    const drawSpeed = () => (isSpeech(state.current) ? h(part("q-btn"), { flat: true, dense: true, noCaps: true, dir: "ltr", label: speedText(state.speed), "aria-label": L("Speed") + ": " + speedText(state.speed), title: L("Speed"), "aria-haspopup": "menu", "data-media-speed": "" },
        { default: () => menu(() => SPEEDS.map((speed) => choice(speed, speedText(speed), speed === state.speed, () => media.setSpeed(speed)))) }) : null);
    // where a book or a film has more than one, the button that shows them, and the one that keeps a bookmark
    const drawChapters = () => (isSpeech(state.current) && state.chapters.length > 1 ? h(part("q-btn"), { flat: true, round: true, icon: "sym_o_toc", "aria-label": L("Chapters"), title: L("Chapters"), "aria-haspopup": "dialog", "data-media-chapters-button": "" },
        { default: () => h(part("q-menu"), { class: "m-media-chapters-menu" }, { default: () => closing(h("div", { class: "m-media-chapters-box", style: { "--m-media-chapters-height": Math.min(420, state.chapters.length * 52) + "px" } }, [h(Chapters)])) }) }) : null);
    const drawBookmark = () => (state.current.bookmark ? button("bookmark_add", L("Bookmark"), () => media.bookmark(), { "data-media-bookmark": "" }) : null);
    const drawVolume = () => h("div", { class: "m-media-volume", dir: "ltr" }, [
        button(state.isMuted || !state.volume ? "volume_off" : "volume_up", state.isMuted ? L("Sound on") : L("Sound off"), () => media.setVolume(state.volume || 1, !state.isMuted && state.volume > 0), { "data-media-mute": "" }),
        h("input", { type: "range", min: 0, max: 100, step: 5, value: Math.round((state.isMuted ? 0 : state.volume) * 100), "aria-label": L("Volume##Sound"), style: { "--m-media-share": (state.isMuted ? 0 : state.volume) * 100 + "%" }, onInput: (event) => media.setVolume(event.target.value / 100) })
    ]);
    const artOf = (entry, size) => h("span", { class: "m-media-art", style: { width: size + "px", height: size + "px" }, "aria-hidden": "true" },
        [entry.artwork ? h("img", { src: entry.artwork, alt: "", loading: "lazy", onError: (event) => { event.target.hidden = true; }, onLoad: (event) => { event.target.hidden = false; } }) : null, icon({ book: "menu_book", video: "movie" }[entry.kind] || "music_note")]);

    // The queue: each entry with a button that plays it and a menu; Alt with the up and down arrows moves it, as its handle does. A group
    // is one line, with its parts below. Places here are of these lines (units), not of entries
    const Queue = {
        name: "mMediaQueue",
        data: () => ({ s: state, from: -1, over: -1, said: "", opened: {} }),
        computed: {
            units() { return this.s.items.length ? units() : []; },
            rows() {
                const items = this.s.items, out = [];
                this.units.forEach(([from, to], unit) => {
                    const entry = items[from], isGroup = to - from > 1, isOpen = isGroup && this.isOpen(unit);
                    out.push({ key: isGroup ? "g" + entry.key : entry.key, entry, index: from, unit, isGroup, isOpen });
                    if (isOpen) for (let i = from; i < to; i++) out.push({ key: items[i].key, entry: items[i], index: i, unit, isPart: true });
                });
                return out;
            }
        },
        methods: {
            isCurrent(unit) { const [from, to] = this.units[unit]; return this.s.index >= from && this.s.index < to; },
            isOpen(unit) { const isOpen = this.opened[this.s.items[this.units[unit][0]].key]; return isOpen === undefined ? this.isCurrent(unit) : isOpen; },
            nameOf(unit) { return titleOf(this.s.items[this.units[unit][0]]); },
            keyOf(unit) { const [from, to] = this.units[unit]; return (to - from > 1 ? "g" : "") + this.s.items[from].key; },
            move(from, to) {
                if (to < 0 || to >= this.units.length || from === to) return;
                const key = this.keyOf(from), name = this.nameOf(from);
                media.move(this.units[from][0], this.units[to][0]);
                this.said = L("{name} is now number {place} of {count}", { name, place: to + 1, count: this.units.length });
                this.$nextTick(() => this.focus(key));
            },
            remove(unit) {
                const other = this.units[unit + 1] ? unit + 1 : unit - 1, next = other >= 0 ? this.keyOf(other) : null;
                this.said = L("{name} is taken out", { name: this.nameOf(unit) });
                media.remove(this.units[unit][0]);
                if (next) this.$nextTick(() => this.focus(next));
            },
            focus(key) { const el = this.$el.querySelector && this.$el.querySelector("[data-media-key='" + key + "'] .m-media-row-name"); if (el) el.focus(); },
            onKeydown(event, unit) {
                const by = { ArrowUp: -1, ArrowDown: 1 }[event.key];
                if (by && event.altKey) { event.preventDefault(); this.move(unit, unit + by); }
                else if (event.key === "Delete") { event.preventDefault(); this.remove(unit); }
            },
            onHandle(event, index) {
                if (event.type === "pointerdown") { if (event.button) return; event.preventDefault(); event.target.setPointerCapture(event.pointerId); this.from = this.over = index; this.held = this.overKey = this.keyOf(index); return; }
                if (this.from < 0) return;
                if (event.type === "pointermove") {
                    const box = this.$el.getBoundingClientRect(), scroller = this.$refs.list.$el;
                    if (event.clientY < box.top + 40) scroller.scrollTop -= 12; else if (event.clientY > box.bottom - 40) scroller.scrollTop += 12;
                    const at = root.document.elementFromPoint(box.left + box.width / 2, event.clientY), row = at && at.closest && at.closest("[data-media-row]");
                    if (row) { this.over = Number(row.dataset.mediaRow); this.overKey = row.dataset.mediaKey; }
                    return;
                }
                this.from = this.over = -1;
                // by what they are: the queue may be another one by now
                const [from, over] = [this.held, this.overKey].map((key) => this.units.findIndex((one, unit) => this.keyOf(unit) === key));
                if (event.type === "pointerup" && from >= 0 && over >= 0) this.move(from, over);
            },
            drawPart({ key, entry, index }) {
                const isCurrent = index === this.s.index;
                return h("div", { key, class: ["m-media-row is-part", isCurrent ? "is-current" : ""], role: "listitem", "data-media-part": index, "data-media-key": key }, [
                    h("button", { type: "button", class: "m-media-row-name", "aria-current": isCurrent ? "true" : undefined, onClick: () => media.jump(index) }, [
                        h("span", { class: "ellipsis" }, media.nameOf(entry)), entry.problem ? h("span", { class: "ellipsis m-media-row-line text-negative" }, entry.problem) : null]),
                    isCurrent ? icon("equalizer", "text-primary") : entry.length ? h("span", { class: "m-media-row-line" }, media.timeText(entry.length)) : null]);
            },
            drawRow(row) {
                if (row.isPart) return this.drawPart(row);
                const { key, entry, index, unit, isGroup, isOpen } = row, isCurrent = this.isCurrent(unit), name = titleOf(entry), last = this.units.length - 1;
                const now = this.units.findIndex((one, i) => this.isCurrent(i)), length = isGroup ? entry.group.length : entry.length, line = !isGroup && entry.problem ? entry.problem : entry.line;
                const act = (id, name, text, run) => closing(h(part("q-item"), { key: id, clickable: true, dense: true, onClick: run }, { default: () => [h(part("q-item-section"), { avatar: true }, { default: () => icon(name) }), h(part("q-item-section"), null, { default: () => text })] }));
                return h("div", { key, class: ["m-media-row", isCurrent ? "is-current" : "", this.from >= 0 && this.over === unit ? (this.over > this.from ? "is-over-after" : "is-over") : ""], role: "listitem", "data-media-row": unit, "data-media-key": key }, [
                    h("span", { class: "m-media-handle", "aria-hidden": "true", onPointerdown: (event) => this.onHandle(event, unit), onPointermove: (event) => this.onHandle(event, unit), onPointerup: (event) => this.onHandle(event, unit), onPointercancel: (event) => this.onHandle(event, unit) }, [icon("drag_indicator")]),
                    h("button", { type: "button", class: "m-media-row-name", "aria-current": isCurrent && !isOpen ? "true" : undefined, "aria-keyshortcuts": "Alt+ArrowUp Alt+ArrowDown Delete", onClick: () => { if (isGroup) media.jumpGroup(index); else media.jump(index); }, onKeydown: (event) => this.onKeydown(event, unit) }, [
                        h("span", { class: "ellipsis" }, name), line ? h("span", { class: ["ellipsis m-media-row-line", line === entry.problem ? "text-negative" : ""] }, line) : null]),
                    isCurrent && !isOpen ? icon("equalizer", "text-primary") : length ? h("span", { class: "m-media-row-line" }, media.timeText(length)) : null,
                    isGroup ? button(isOpen ? "expand_less" : "expand_more", L("Parts of {name}", { name }), () => { this.opened[entry.key] = !isOpen; }, { dense: true, "aria-expanded": String(isOpen), "data-media-parts": "" }) : null,
                    h(part("q-btn"), { flat: true, round: true, dense: true, icon: "sym_o_more_vert", "aria-label": L("What to do with {name}", { name }), "aria-haspopup": "menu" }, { default: () => h(part("q-menu"), null, { default: () => h(part("q-list"), null, { default: () => [
                        !isCurrent && now !== unit - 1 ? act("next", "playlist_play", L("Play next"), () => this.move(unit, unit > now ? now + 1 : now)) : null,
                        unit > 0 ? act("up", "arrow_upward", L("Move up"), () => this.move(unit, unit - 1)) : null,
                        unit < last ? act("down", "arrow_downward", L("Move down"), () => this.move(unit, unit + 1)) : null,
                        act("out", "playlist_remove", L("Take out"), () => this.remove(unit))] }) }) })
                ]);
            },
            /** to the entry that plays */
            showCurrent() {
                const at = this.rows.findIndex((row) => row.index === this.s.index && (row.isPart || !row.isOpen));
                if (this.$refs.list && at > 3) this.$refs.list.scrollTo(at, "center-force");
            }
        },
        mounted() { this.$nextTick(() => this.showCurrent()); },
        render() {
            return h("div", { class: "m-media-queue" }, [
                h(part("q-virtual-scroll"), { ref: "list", items: this.rows, virtualScrollItemSize: 52, class: "m-media-queue-list", role: "list", "aria-label": L("Queue") }, { default: ({ item }) => this.drawRow(item) }),
                h("div", { class: "m-visually-hidden", role: "status", "aria-live": "polite" }, this.said)
            ]);
        }
    };

    // The chapters of the whole, each a button that goes to it
    const Chapters = {
        name: "mMediaChapters",
        data: () => ({ s: state }),
        methods: {
            drawRow({ title, start }, n) {
                const isCurrent = n === this.s.chapter, next = this.s.chapters[n + 1], length = (next ? next.start : this.s.wholeLength) - start;
                return h("div", { key: n, class: ["m-media-row is-part", isCurrent ? "is-current" : ""], role: "listitem" }, [
                    h("button", { type: "button", class: "m-media-row-name", "aria-current": isCurrent ? "true" : undefined, "data-media-chapter": n, onClick: () => media.toChapter(n) }, [
                        h("span", { class: "ellipsis" }, title || L("Chapter {number}", { number: n + 1 })), h("span", { class: "m-media-row-line" }, media.timeText(start))]),
                    isCurrent ? icon("equalizer", "text-primary") : length > 0 ? h("span", { class: "m-media-row-line" }, media.timeText(length)) : null]);
            }
        },
        mounted() { this.$nextTick(() => { if (this.$refs.list && this.s.chapter > 3) this.$refs.list.scrollTo(this.s.chapter, "center-force"); }); },
        render() {
            return h("div", { class: "m-media-chapters" }, [h(part("q-virtual-scroll"), { ref: "list", items: this.s.chapters, virtualScrollItemSize: 52, class: "m-media-queue-list", role: "list", "aria-label": L("Chapters") },
                { default: ({ item, index }) => this.drawRow(item, index) })]);
        }
    };

    const Bar = {
        name: "mMediaBar",
        data: () => ({ s: state }),
        computed: {
            isNarrow() { return this.$q.screen.width < 600; },
            isWide() { return this.$q.screen.width >= 1000; }
        },
        mounted() {
            this.offs = [];
            this.place();
            if (moqui.setFootHeight && root.ResizeObserver) {
                const measure = () => moqui.setFootHeight(this.$el.getBoundingClientRect ? this.$el.getBoundingClientRect().height : 0);
                const sized = new root.ResizeObserver(measure);
                sized.observe(this.$el);
                measure();
                this.offs.push(() => { sized.disconnect(); moqui.setFootHeight(0); });
            }
            if (moqui.back && moqui.back.track) this.offs.push(moqui.back.track(this, () => state.isQueueShown, () => { state.isQueueShown = false; }));
            const words = { mediaPlay: [L("Play or pause"), media.toggle], mediaNext: [L("Next##Item"), media.next], mediaPrevious: [L("Previous##Item"), media.previous], mediaQueue: [L("Show the queue"), () => { state.isQueueShown = true; }] };
            // no keys of their own: a KEYMAP preference gives them some, as those of the floating windows
            const own = (moqui.keymap && moqui.keymap.overrides && moqui.keymap.overrides.global) || {};
            if (moqui.keymap) this.offs.push(moqui.keymap.registerScope("global", Object.keys(words).map((action) => ({ keys: own[action] || "", action, label: words[action][0], run: () => { words[action][1](); return true; } }))));
            if (moqui.shellPalette && moqui.shellPalette.registerActions) this.offs.push(moqui.shellPalette.registerActions("media", () => Object.keys(words).map((action) => ({ title: words[action][0], subtitle: L("Player"), icon: "sym_o_play_circle", run: words[action][1] }))));
        },
        updated() { this.place(); },
        beforeUnmount() { media.setBarBox(null); this.offs.forEach((off) => off()); },
        methods: {
            place() { media.setBarBox(this.$refs.video || null); },
            openPage() {
                const page = this.s.current && this.s.current.page, shell = moqui.webrootVue;
                if (page && shell && shell.setUrl) { state.isQueueShown = false; shell.setUrl(page); } else state.isQueueShown = !state.isQueueShown;
            },
            queueButton() { return button("queue_music", L("Queue"), () => { state.isQueueShown = !state.isQueueShown; }, { "aria-haspopup": "dialog", "aria-expanded": String(this.s.isQueueShown), "data-media-queue": "" }); },
            drawName(entry) {
                const s = this.s, line = s.message || lineOf(entry);
                return h("button", { type: "button", class: "m-media-name", title: titleOf(entry), "data-media-name": "", onClick: this.openPage }, [
                    h("span", { class: "ellipsis m-media-title" }, titleOf(entry)),
                    line ? h("span", { class: ["m-media-line", s.message ? "is-word" : "ellipsis", s.status === "failed" ? "text-negative" : ""], "data-media-message": s.message ? "" : undefined }, line) : null]);
            },
            // The server has a later place of this one, from another device: the question. The focus goes back to where it was before it
            settle({ event, from }, isGoing) {
                const box = event.currentTarget.closest("[data-media-panel], [data-media-bar]");
                media.settleConflict(isGoing);
                this.$nextTick(() => { const to = from || (box && box.querySelector("[data-media-play]")); if (to) to.focus(); });
            },
            drawAsk() {
                const { conflict, items } = this.s;
                return conflict ? h(moqui.mediaProgress.components["m-media-ask"], { text: conflict.text, canGo: items.some((one) => one.id === conflict.id), onGo: (done) => this.settle(done, true), onStay: (done) => this.settle(done, false) }) : null;
            },
            drawPanel(entry) {
                const s = this.s;
                return h(part("q-card"), { class: "m-media-panel", "data-media-panel": "" }, { default: () => [
                    h("div", { class: "m-media-panel-head row items-center no-wrap" }, [h("div", { class: "col text-subtitle1 ellipsis" }, L("Queue") + " · " + units().length),
                        button("close", L("Close"), () => { state.isQueueShown = false; }, { "data-media-panel-close": "" })]),
                    this.drawAsk(),
                    h("div", { class: "m-media-panel-now" }, [h("div", { class: "row items-center no-wrap" }, [artOf(entry, 56), this.drawName(entry)]), h(Place), h(Left), drawTransport(),
                        h("div", { class: "row items-center justify-center" }, [drawOrder(), drawChapters(), drawBookmark(), drawSpeed(), h(Sleep), drawVolume()])]),
                    h(Queue, { class: "col" }),
                    h("div", { class: "row q-pa-sm" }, [h(part("q-btn"), { flat: true, noCaps: true, dense: true, class: "q-px-sm", icon: "sym_o_stop_circle", label: endText(), "data-media-end": "", onClick: () => media.clear() })])
                ] });
            }
        },
        render() {
            const s = this.s, entry = s.current;
            if (!entry) return null;
            const isVideo = entry.kind === "video";
            const video = isVideo && !s.isVideoTaken;
            const parts = [
                // its element is put into the box by the store
                isVideo ? h("div", { key: "video", ref: "video", class: "m-media-bar-video", hidden: !video, onClick: this.openPage }) : h("span", { key: "art", class: "m-media-art-place", onClick: this.openPage }, [artOf(entry, this.isNarrow ? 40 : 48)]),
                this.drawName(entry)
            ];
            if (this.isNarrow) parts.push(isSpeech(entry) ? button("replay_" + media.skipSeconds(), L("Back {count} seconds", { count: media.skipSeconds() }), () => media.skip(-media.skipSeconds())) : null, drawPlay(),
                isSpeech(entry) ? null : button("skip_next", L("Next##Item"), () => media.next(), { disable: !media.canNext(), "data-media-next": "" }), this.queueButton());
            else parts.push(h("div", { class: "m-media-middle" }, [drawTransport(), h(Place)]),
                h("div", { class: "m-media-more" }, [this.isWide ? drawOrder() : null, drawChapters(), this.isWide ? drawBookmark() : null, drawSpeed(), h(Sleep), this.isWide ? drawVolume() : null, this.queueButton(), button("close", endText(), () => media.clear(), { "data-media-close": "" })]));
            return h(part("q-footer"), { class: ["m-media-foot", this.isNarrow ? "m-media-foot--narrow" : ""], role: "region", "aria-label": L("Player"), "data-page-foot": "", "data-media-bar": "", "data-assist-self": "" }, { default: () => [
                this.isNarrow ? h(Line) : null,
                s.isQueueShown ? null : this.drawAsk(),
                h("div", { class: "m-media-foot-row" }, parts),
                h("div", { class: "m-visually-hidden", role: "status", "aria-live": "polite", "data-media-said": "" }, [s.message, s.conflict && s.conflict.text].filter(Boolean).join(". ")),
                h(part("q-dialog"), { modelValue: s.isQueueShown, "onUpdate:modelValue": (isShown) => { state.isQueueShown = isShown; }, position: this.isNarrow ? "bottom" : "right", fullHeight: !this.isNarrow, "aria-label": L("Player") }, { default: () => (state.current ? this.drawPanel(state.current) : null) })
            ] });
        }
    };

    // the speed, the bookmark and the sleep timer of what plays, as the bar has them
    const Tools = {
        name: "mMediaTools",
        render: () => (state.on && isSpeech(state.current) ? h("div", { class: "m-media-tools", "data-media-tools": "" }, [drawSpeed(), drawBookmark(), h(Sleep)]) : null)
    };

    media.components = { "m-media-bar": Bar, "m-media-queue": Queue, "m-media-chapters": Chapters, "m-media-left": Left, "m-media-tools": Tools };
    if (typeof module !== "undefined" && module.exports) module.exports = media;
})(globalThis);
