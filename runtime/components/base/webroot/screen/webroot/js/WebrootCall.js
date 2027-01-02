/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * Calls in the browser (plans/archive/Comms-Framework.md §6.3, §6.6, W1): the page's call store (moqui.call), the media of the call
 * this page is in, and the shell's parts of a call: the ring bar in every tab of the user and the LiveCall window that
 * keeps a call while the user goes to another screen (m-call-dock, which the shell puts in its canvas), and m-call, the
 * lobby and call view a Call screen shows (any app may embed one by callSessionId; the services check the user's part).
 *
 * The state of a call comes from the call services (the Calls screen's JSON transitions under the Comms app, config.calls)
 * and their pushes on chatUser:<me> ({kind: 'call', action, call}). The media goes through the server's SFU: one
 * RTCPeerConnection, signaled with rtc frames on the notification socket (join with the offer, the SFU's offers as other
 * people's tracks come and go, answers, candidates; replies on rtc:<callSessionId>). The SFU is the polite side: when both
 * offer at once this page keeps its own and ignores the SFU's, which offers again. Camera video goes in three simulcast
 * layers (rids l, m, h); the SFU sends each subscriber the one that fits. After the socket comes back, or the SFU says the
 * media was lost, the page joins again, which takes the leg's next generation and fences the old connection.
 *
 * On a bad network (plans/archive/Comms-Messaging.md §8.3 items 8-15, "The network" below): a lost path or a network change
 * restarts ICE on the same connection before any new join; getStats gives the quality icon (m-call-network) and "Your
 * network is weak"; an encrypted call leaves RED out, and every call asks DTX of its Opus. A one-to-one call of two
 * users of this server goes peer to peer when its view says direct, signaled with rtc peer frames, and moves to the
 * media server when it cannot connect or a third person comes.
 *
 * An end-to-end encrypted call (W8, view.e2ee): before its media this page takes its crypto device (moqui.callKeys,
 * WebrootCallKeys.js), names it on its leg (register#CallDevice, or with the answer or join), and SFrame-encrypts what it
 * sends and decrypts what it receives in an RTCRtpScriptTransform worker; a browser that cannot is refused, with a notice,
 * and never joins without encryption.
 *
 * The desktop client's main window (its shell, plans/archive/Mobile-Desktop.md §4) shows the comms app's Call and Dialer screens
 * with these components, precompiled (WebrootCall.render.js, loaded with this file), and owns the calls, with the crypto
 * device of the encrypted ones: an app window rings silently and opens a call it answers, joins, returns to or starts in
 * the main window (moquiDesktop.openInShell), and never ends the main window's call. A call that a page takes part in
 * through its own screen's transitions (join's through) is that page's, in an app window too. While the server is out of reach
 * (moqui.connection, never on the web) a call says it needs a connection.
 *
 * Loaded after MoquiLib.js and before WebrootVue.qvt.js (qapps.xml), with WebrootCall.render.js, the render functions of
 * its components (precompiled; qvt.applyRenders uses them): its components are in moqui.qvtComponents, and the shell
 * root calls moqui.call.start(root) once mounted. Device choices are kept in this browser only (Settings, Calls).
 */
(function (root) {
    "use strict";
    const moqui = (root.moqui = root.moqui || {});
    const reactive = (obj) => (root.Vue && root.Vue.reactive ? root.Vue.reactive(obj) : obj);
    const t = (text) => moqui.t(text);
    const SETTINGS_KEY = "moqui.call.settings";
    // the transitions of the calls that go by a screen's own (call.paths), for this tab: a reload keeps them
    const PATHS_KEY = "moqui.call.paths", PATHS_MOST = 20;
    // the direct path: how long two pages that know each other try to connect peer to peer before the media server
    const DIRECT_WAIT_MS = 8000;
    const LAYERS = [
        { rid: "l", scaleResolutionDownBy: 4, maxBitrate: 150000 },
        { rid: "m", scaleResolutionDownBy: 2, maxBitrate: 500000 },
        { rid: "h", maxBitrate: 1500000 }
    ];

    // what is received of a person's video, from nothing up, as the media server names it
    const LAYER_RANK = ["none", "low", "mid", "high"];

    function readSettings() {
        try {
            const text = root.localStorage && root.localStorage.getItem(SETTINGS_KEY);
            return Object.assign({ audioIn: "", videoIn: "", audioOut: "", joinMuted: false, pushToTalk: false, cameraOff: false, ringtone: true }, text ? JSON.parse(text) : {});
        } catch (e) {
            return { audioIn: "", videoIn: "", audioOut: "", joinMuted: false, pushToTalk: false, cameraOff: false, ringtone: true };
        }
    }
    function writeSettings(settings) {
        try {
            if (root.localStorage) root.localStorage.setItem(SETTINGS_KEY, JSON.stringify(settings));
        } catch (e) {
            /* a private window: the choices last for this page only */
        }
    }

    const state = reactive({
        // the calls this page knows, by callSessionId (each as get#Call shows it), and the ones ringing for me
        calls: {},
        ringing: [],
        // the call this page is in: its id, leg and media
        current: null,
        legId: null,
        phase: "idle", // idle, joining, connected, reconnecting
        // a phone turned on its side: the stage takes the screen's height
        phoneLandscape: false,
        error: "",
        muted: false,
        // joined to listen (join's listenOnly): no microphone was asked for yet (addAudio)
        listenOnly: false,
        // how loud each person is heard here, 0 to 1, by call and leg (setVolume), until the call ended; a leg without one is
        // heard in full
        volumes: {},
        // the calls of the chat rooms this page watches (watchRooms), by chatRoomId: {callSessionId or null, inCount}
        roomCalls: {},
        // who rang the user for a call, by callSessionId: their name, as the ring said it
        callers: {},
        // the calls that were made one with another while this page was in them, {callSessionId: the one that goes on}
        mergedTo: {},
        // whether the small window of the call on a phone is folded to a line of its buttons (m-call-dock)
        smallFolded: true,
        // the calls whose lobby a page of its own shows (showLobby), {callSessionId: how many}
        lobbies: {},
        // the transitions that the screen a call goes through has not (join's without), by callSessionId
        without: {},
        // push-to-talk (settings.pushToTalk): the talk key or button held now, and the hint that the user speaks while
        // it is not
        talking: false,
        talkHint: false,
        cameraOff: false,
        audioOnly: false,
        localStream: null,
        // the other people's media: {legId: {legId, name, stream, connected, muted, cameraOff, hand, handOrder}}
        remotes: {},
        quality: null,
        startedAt: 0,
        // the leg speaking now (the SFU's activeSpeaker), the layout, my screen share and raised hand
        speaker: null,
        layout: "grid", // grid, speaker
        sharing: false,
        // the mobile app's native screen share: its screen leg (shareNative), while it lasts
        screenLegId: null,
        stage: {kind:null,callLegId:null,requests:[]}, stageRevision:-1, following:false,followDenied:false, inkStrokes:[], shareMode:"CsmAnyone", picking:false, capture:null,
        // handOrder: the raised hands' numbers in the order they went up, the lowest first, as the media server gives them
        // (0: down, or not told yet)
        hand: false,
        handOrder: 0,
        participantsOpen: false,
        // a guest waiting in the lobby of a call link's meeting: {callSessionId, guestName}, for the dock
        lobbyNotice: null,
        settings: readSettings(),
        capabilities: null,
        // live captions of the current call (W6): whether the CC button shows (allowed), whether they are on, who
        // transcribes (the notice), why they are unavailable, and the last lines {key, leg, name, text, gap, at}; a kept
        // transcript (plans/archive/Machine-Learning.md §2.9): its notice {keptBy, ackRequired, state, pauseReason}, whether this
        // user may keep one (a host), and this leg's answer {acknowledged, withdrawn}
        captions: { allowed: false, on: false, provider: "", local: false, unavailable: null, lines: [], assist: false, assistAllowed: false,
            transcript: null, transcriptAllowed: false, myTranscript: null, assistLook: false, assistLive: false, assistLiveAllowed: false, assistWith: null,
                // Assist watches (docs/ai/Assist.md, Watching a call): a host lets it, may let it, this user does, and what of theirs it sees now
                assistWatch: false, assistWatchAllowed: false, myWatch: true, watched: null },
        // Assist's pictures of shared screens in this call ({id, leg, of, by, at}, the last few), and that this user just
        // turned them off here, until the server has it (docs/ai/Assist.md, A shared screen)
        looks: [], lookOff: false,
        // a voice agent's legs in the current call (docs/interfaces/Call-Agent.md), by legId: its played clock
        // {playedMs, queuedMs, at (performance.now() when it came)} and whether it speaks now
        agents: {},
        agentFaceVersion: 0,
        // recording (W5), by callSessionId: {enabled, ackRequired, canRecord, recording: {callRecordingId, state, pauseReason,
        // kind, ackRequired} or null, myConsent: {acknowledged, withdrawn, ackRequired} or null, failed}
        recordingOf: {},
        // V5: the call-context providers' answer for a phone call, by callSessionId (a screen pop: who it is, open records)
        contextOf: {},
        // W8: why this browser cannot take part in an end-to-end encrypted call: {callSessionId, reasonCode, message}
        e2eeNotice: null,
        // the network (plans/archive/Comms-Messaging.md §8.3 items 10-15): the media path of the current call, direct (peer to
        // peer) or relay (the media server), and its quality from getStats: {level: good, fair or poor, loss, rtt,
        // jitter (seconds), weak: the uplink is the cause}
        path: null,
        network: null,
        // the call's flow and screen (plans/archive/Comms-Messaging.md §8.3 items 1-7, phase 4): the call shown in the side panel
        // on a desktop (its callSessionId); the picture-in-picture window ("window": Document Picture-in-Picture);
        // the prompt when another person turns their video on or off ({legId, name, on}); the call this page put on hold to
        // answer another ({callSessionId, legId, video, name}); the call that moved to the user's other device
        // ({callSessionId}); the devices to send to and from (speaker and flip), and the camera's facing
        panel: null,
        pip: null,
        videoPrompt: null,
        held: null,
        movedAway: null,
        outputs: [],
        cameras: [],
        facing: "user",
        // the mobile app's native call (plans/archive/Comms-Messaging.md §8.3 items 4, 5): its audio route through Telecom
        // ({route, routes}: earpiece, speaker, wired, bluetooth), and the app in picture-in-picture
        hostAudio: null,
        hostPip: false,
        // the Assist presenter of the current call (plans/archive/Assist-Presenter.md §2.10): its last notice ({presenterSessionId,
        // state, agentName, account, externalWeb, guestsView, size, pauseReason, directors, queue, acts}) or null; the
        // internal screen its browser shows, for Open in my view ({path, params}); the Add Assist presenter dialog
        presenter: null,
        presenterPage: null,
        presenterDialog: false
    });
    const landscapeQuery = root.matchMedia ? root.matchMedia("(orientation: landscape) and (max-height: 32rem)") : null;
    if (landscapeQuery) {
        state.phoneLandscape = landscapeQuery.matches;
        landscapeQuery.addEventListener?.("change", (event) => { state.phoneLandscape = event.matches; });
    }

    const call = {
        state,
        started: false,
        vm: null,
        me: null,
        pc: null,
        generation: 0,
        pendingOffer: false,
        unsubscribe: null,
        trackSources: {},
        tracks: {},
        sentLayers: {},
        offScreen: false,
        ringtone: null,
        nextId: 1,
        captureEpoch: 0,
        // the direct path's connection and its signaling state (connectDirect), and the calls this page keeps on the
        // media server once one moved there (toRelay); while the other person moves the call to another device of theirs,
        // the first connection, to the leg it moves from (directMoveTo)
        direct: null,
        directOld: null,
        relayOnly: {},
        // the transitions a call goes through when they are not the Comms app's (join's through), by callSessionId; kept
        // for the tab, as a call the user is still in after a reload is resumed and left by them
        paths: {},
        // the calls this page left: their lobby turns no camera or microphone on by itself, as who left is done with them
        left: new Set(),
        // whether the camera was asked for where a call was started that turned out to go on already, for its lobby
        asked: {},

        // ---- the call transitions: the Comms app's, or for one call those of the screen it was joined through ----
        // The Comms app for the page the user is on: of its suite, else of no suite, else calls.appRoot
        appRoot() {
            const calls = (moqui.config && moqui.config.calls) || {};
            const roots = calls.appRoots || [];
            const of = (suite) => roots.find((root) => (root.suite || "") === suite);
            const own = moqui.pageSuite && (of(moqui.pageSuite) || of(""));
            return own ? own.path : calls.appRoot || "/qapps/BasicComms";
        },
        // Every Comms app the user may open, by the paths of their transitions
        appPaths() {
            const roots = ((moqui.config && moqui.config.calls && moqui.config.calls.appRoots) || []).map((root) => root.path);
            return [call.appRoot(), ...roots, "/qapps/BasicComms"].map((path) => path.replace(/^\/qapps\//, "/apps/"));
        },
        base(callSessionId) {
            return (callSessionId && call.paths[callSessionId]) || "/apps" + call.appRoot().replace(/^\/qapps/, "") + "/Calls";
        },
        // A base path of transitions as a page gives it: a path of this server, since what is sent there carries the
        // session's token. Null for none.
        pathOf(through) {
            if (through == null || through === "") return null;
            const path = String(through).replace(/\/+$/, "");
            if (!/^\/[\w.~%-][\w.~%\/-]*$/.test(path)) throw new Error("not a path of this server: " + through);
            return path;
        },
        // without: the names of those the screen has not (has); those known of it already when it says none
        keepPath(callSessionId, path, without) {
            const isSame = (call.paths[callSessionId] || null) === path, known = state.without[callSessionId] || [];
            const names = !path ? [] : without ? Array.from(without, String) : isSame ? known : [];
            if (isSame && names.join() === known.join()) return;
            delete call.paths[callSessionId];
            delete state.without[callSessionId];
            if (path) call.paths[callSessionId] = path;
            if (names.length) state.without[callSessionId] = names;
            const last = Object.fromEntries(Object.entries(call.paths).slice(-PATHS_MOST).map(([id, one]) => [id, [one].concat(state.without[id] || [])]));
            try { root.sessionStorage.setItem(moqui.scopedKey(PATHS_KEY), JSON.stringify(last)); } catch (e) { /* for this page only */ }
        },
        keptPaths() {
            const paths = {};
            try {
                for (const [id, [path, ...without]] of Object.entries(JSON.parse(root.sessionStorage.getItem(moqui.scopedKey(PATHS_KEY))) || {})) {
                    paths[id] = call.pathOf(path);
                    if (without.length) state.without[id] = without;
                }
            } catch (e) { /* none, or not ours */ }
            return paths;
        },
        // Whether the screen a call goes through has that transition, for a control that needs it; the call of this page when
        // none is named. The Comms app's has them all
        has(name, callSessionId) {
            return !(state.without[callSessionId || state.current] || []).includes(name);
        },
        // A page that asks in its own way whether the user comes into a call says so, for as long as it does: the bar "You are
        // in a call" is not over it, which offers the same. Answers the function that ends it
        showLobby(callSessionId) {
            if (!callSessionId) return () => {};
            const { lobbies } = state;
            lobbies[callSessionId] = (lobbies[callSessionId] || 0) + 1;
            let ended = false;
            return () => {
                if (ended) return;
                ended = true;
                if (!--lobbies[callSessionId]) delete lobbies[callSessionId];
            };
        },
        callUrl(callSessionId) {
            return call.appRoot() + "/Calls/Call?callSessionId=" + encodeURIComponent(callSessionId);
        },

        // ---- the desktop client: offline, and its app windows, whose main window (the shell) owns the calls ----
        // the server out of reach (moqui.connection, the desktop client's host; never on the web): a call needs it
        offline() {
            return !!(moqui.connection && moqui.connection.offline);
        },
        offlineText() {
            return t("Calls need a connection to the server: try again when it is back.");
        },
        needsConnection() {
            if (!call.offline()) return false;
            if (moqui.notifyMessages) moqui.notifyMessages([{ type: "info", message: call.offlineText() }]);
            return true;
        },
        // an app window of the desktop client leaves encrypted calls to its main window, which holds the crypto device
        // (WebrootCallKeys.js elsewhere) and shows the comms app's Calls (moquiDesktop.openInShell)
        keysElsewhere() {
            return !!(moqui.callKeys && moqui.callKeys.elsewhere && moqui.callKeys.elsewhere());
        },
        // An app window of the desktop client (its host gives openInShell): the main window owns every call, so one has a
        // single owner of its media; here a call does not ring aloud or notify, and Answer, Join, Return and a call
        // started here open the call's screen there.
        canOpenInShell() {
            const host = root.moquiDesktop;
            return !!(host && typeof host.openInShell === "function");
        },
        inAppWindow() {
            return call.canOpenInShell();
        },
        // whether a call is taken in the main window: from an app window, but for one that its page shows itself, through its
        // own screen's transitions (options.through), which the main window has no screen for
        takenInShell(options) {
            return call.inAppWindow() && !(options && options.through);
        },
        // the call's screen in the main window, with the camera off when audio only was asked for, and with no device opened
        // for one who joins to listen; a preview's stream goes off here
        toShell(callSessionId, options) {
            const { video, listenOnly, stream } = options || {};
            call.stopStream(stream);
            return call.openInShell(call.callUrl(callSessionId) + (listenOnly ? "&listenOnly=true" : video === false ? "&video=false" : ""))
                .then(() => ({ reasonCode: "elsewhere", callSessionId }));
        },
        // a call this page has a leg in (a dial, a call started or moved here): its media here, or in the main window from an
        // app window; one with transitions of its own (options.through) opens no call page, as the page that asks shows it
        take(callSessionId, legId, options) {
            if (call.takenInShell(options)) return call.toShell(callSessionId, options);
            if (!(options && options.through)) call.show(callSessionId);
            return call.join(callSessionId, legId, options || {});
        },
        openInShell(path) {
            const host = root.moquiDesktop;
            if (!host || typeof host.openInShell !== "function") return Promise.resolve(false);
            return host.openInShell(path).then(() => true, (err) => {
                if (moqui.notifyMessages) moqui.notifyMessages([], (err && err.message) || String(err));
                return false;
            });
        },
        // about the call its params name, through that call's transitions; through: other ones, for a call not joined yet
        request(name, params, method, quiet, through) {
            const about = params ? (typeof params.get === "function" ? params.get("callSessionId") : params.callSessionId) : null;
            return moqui.request((call.pathOf(through) || call.base(about)) + "/" + name, { method: method || "POST", params: params || {} }).then((result) => {
                const json = result.json || {};
                if (json.errors && !quiet) {
                    if (moqui.notifyMessages) moqui.notifyMessages([], json.errors);
                    else console.warn(json.errors);
                }
                if (json.call) call.remember(json.call);
                return json;
            });
        },
        // the mobile app's native call (a ring answered on the phone's call screen) lasts while the shell has the call:
        // joined, left, and its call screen shown or left (over the lock screen the app shows only that)
        // joined, left, held (call waiting: the native call stays; an older app that does not know it keeps "joined"), and
        // its call screen shown or left (over the lock screen the app shows only that)
        // name: the call's name for a car or a watch (the room, or the other people), with joined; a promise of the ask, so
        // what follows goes after it
        // What a call is called, the same wherever it is named: its chat room's name, which the server says to those of the room
        // (a direct call's room has none), else the other people, else who called. Never the user alone; "" for none of these
        nameOfCall(view) {
            if (!view) return "";
            return view.roomName || (view.participants || []).filter((p) => p.userId !== call.me).map((p) => p.displayName).filter((n) => n).join(", ")
                || (view.startedByUserId !== call.me && view.startedByName) || "";
        },
        titleOf(view) { return call.nameOfCall(view) || t("Call"); },
        // the mobile app's native call joined: joined with its name first, then its kind once that is told (the kind's
        // default route needs the call there)
        tellJoined(callSessionId, kind) {
            // with this page's leg, which the mobile app leaves for it when the page is lost (its renderer gone)
            return call.hostCallState(callSessionId, "joined", call.nameOfCall(state.calls[callSessionId]), state.current === callSessionId ? state.legId : null)
                .then(() => call.hostCallState(callSessionId, kind));
        },
        // the call screen shown and gone, with a token of its mount: an older screen's offScreen that comes after a newer
        // screen's screen is ignored by the app, so the call screen counts as shown
        screenSeq: 0,
        screenToken() {
            call.screenSeq += 1;
            return String(Math.floor(root.performance && performance.timeOrigin ? performance.timeOrigin : Date.now()) * 1000 + call.screenSeq);
        },
        hostCallState(callSessionId, what, name, legId) {
            const host = root.moquiDesktop;
            if (!host || typeof host.callState !== "function") return Promise.resolve();
            try {
                const asked = host.callState(callSessionId, what, name || "", legId || "");
                return Promise.resolve(asked).catch(() => null);
            } catch (e) {
                /* an app that does not know this state */
                return Promise.resolve();
            }
        },
        // whether this call screen answers the call by itself: only the mobile app's host says so, once, for the call
        // the user answered on the phone; never on the web or for a link
        takeHostAnswer(callSessionId) {
            const host = root.moquiDesktop;
            if (!host || typeof host.takeAnswer !== "function" || typeof host.callState !== "function") return Promise.resolve(false);
            return host.takeAnswer(callSessionId).then((taken) => taken === true, () => false);
        },
        // the revision of the view that each call has, by callSessionId and startedDate: a server whose data was made anew gives the same ids again
        taken: new Map(),
        remember(view) {
            if (!view || !view.callSessionId) return;
            // an answer that was asked for before somebody joined can come after the push that tells of them: the older view says
            // nothing any more. The revision it came with is kept here, as a stage frame moves the one of the view
            const key = view.callSessionId + " " + (view.startedDate || ""), revision = Number(view.revision) || 0, taken = call.taken.get(key) || 0;
            if (revision && revision < taken) return;
            if (revision) call.taken.set(key, revision);
            state.calls[view.callSessionId] = view;
            if (view.callSessionId === state.current) {
                call.stageFrame(view);
                // who came with a second tab, or is there with one again, is told by another name
                for (const remote of Object.values(state.remotes)) remote.name = call.nameOf(remote.legId);
            }
            // W8: an encrypted call's roster, for its keys
            if (moqui.callKeys && moqui.callKeys.state.active && moqui.callKeys.state.callSessionId === view.callSessionId) moqui.callKeys.onView(view);
            // a ring whose time ran out rings no more, though the call goes on for the others (the server ends the offer later)
            const ringEnd = Number(view.ringExpireDate) || 0;
            const ringingForMe = view.status !== "ended" && view.myLegStatus === "offered" && (!ringEnd || ringEnd > Date.now());
            call.ringEndTimer(view.callSessionId, ringingForMe ? ringEnd : 0);
            const at = state.ringing.indexOf(view.callSessionId);
            if (ringingForMe && at < 0) state.ringing.push(view.callSessionId);
            // V5: who a phone caller is, once a call, when it rings for me or I am in it
            if (view.kind === "phone" && view.status !== "ended" && !(view.callSessionId in state.contextOf)) call.loadContext(view.callSessionId);
            if (!ringingForMe && at >= 0) state.ringing.splice(at, 1);
            call.ring(state.ringing.length > 0);
            if (view.status === "ended") {
                call.keepPath(view.callSessionId, null);
                delete state.volumes[view.callSessionId];
                delete state.callers[view.callSessionId];
                call.left.delete(view.callSessionId);
            }
            // the direct path: the other page answered (say hello), or the call is no longer one of two (to the media server)
            if (state.current === view.callSessionId) call.directViewChanged(view);
            call.heldView(view);
        },
        // the timer that looks at a ringing call again once its ring expires (remember drops it then); none for a ring
        // that ended or has no expiry
        ringEndTimer(callSessionId, ringEnd) {
            const timers = call.ringTimers || (call.ringTimers = {});
            if (timers[callSessionId]) { clearTimeout(timers[callSessionId]); delete timers[callSessionId]; }
            if (!ringEnd) return;
            timers[callSessionId] = setTimeout(() => {
                delete timers[callSessionId];
                const view = state.calls[callSessionId];
                if (view) call.remember(view);
            }, Math.max(0, ringEnd - Date.now()) + 50);
        },
        // Call waiting across a reload or a socket that came back: the server keeps a held leg (hold#OwnLeg) with no
        // socket, and marks it held in the call's view; a page with no call on hold takes it as its own (Resume), and a
        // held call that ended, or whose leg moved or left, is held no more.
        heldView(view) {
            const held = state.held;
            if (held && held.callSessionId === view.callSessionId) {
                const leg = (view.participants || []).flatMap((p) => p.legs || []).find((l) => l.callLegId === held.legId);
                if (view.status === "ended" || !leg || leg.status !== "answered") call.dropHeld(held);
                return;
            }
            if (held || view.status === "ended" || view.callSessionId === state.current || view.myLegStatus !== "answered") return;
            const mine = (view.participants || []).filter((p) => p.userId === call.me);
            // this tab's leg, where the view tells the tabs apart: another tab's is not resumed here
            const legs = mine.flatMap((p) => p.legs || []);
            const leg = legs.some((l) => l.tab) ? call.legHere(view) : legs.find((l) => l.callLegId === view.myLegId);
            if (!leg || !leg.held || leg.live) return;
            const name = call.nameOfCall(view);
            state.held = { callSessionId: view.callSessionId, legId: leg.callLegId, video: false, name };
            // whose page is gone, that of another tab of theirs as may be: it is taken over with a leg of this tab's
            if (moqui.tab && !leg.tab) state.held.found = true;
        },

        // ---- the store: started once the shell is mounted ----
        start(vm) {
            if (call.started || !vm || !vm.userId || !(moqui.config || {}).calls) return;
            call.started = true;
            call.vm = vm;
            vm.addUrlListener?.(call.followLocalNav);
            call.me = vm.userId;
            const client = vm.notificationClient;
            if (client) {
                client.registerListener("chatUser:" + call.me, call.receive);
                if (client.onState) client.onState((open) => {
                    if (open && state.current) call.rejoin();
                    // what was pushed while the socket was away is asked for
                    if (open === "open") call.askRooms(Array.from(call.roomWatches.keys()));
                });
            }
            call.listenForNetworkChanges();
            call.loadActive();
            // the desktop client's connection back: the calls ringing and going on now
            if (moqui.onConnection) moqui.onConnection((offline) => { if (!offline) call.loadActive(); });
        },
        // of nobody who has no app with calls, as somebody of a household with Comms off
        loadActive() {
            const roots = moqui.config && moqui.config.calls && moqui.config.calls.appRoots;
            if (roots && !roots.length) return Promise.resolve();
            return call.request("activeCalls", {}, "GET").then((json) => (json.callList || []).forEach(call.remember), () => null);
        },

        // A push on chatUser:<me>: its message (JSON text, or already an object) when it is a call's
        receive(jsonObj) {
            let data = jsonObj ? jsonObj.message : null;
            if (typeof data === "string") {
                try { data = JSON.parse(data); } catch (err) { data = null; }
            }
            if (data && (data.type === "roomCall" || data.kind === "roomCall")) return call.roomCallPush(data);
            // the user's place in a watched room is another now (joined, left, taken out): what they may see is asked again
            if (data && data.kind === "room" && call.roomWatches.has(data.chatRoomId)) {
                if (data.action === "left") delete state.roomCalls[data.chatRoomId];
                call.askRooms([data.chatRoomId]);
            }
            if (!data || data.kind !== "call") return;
            if (data.call) call.remember(data.call);
            // V5: a merge moved this page's leg into another call: its media joins that call's room with the same leg
            if (data.action === "moved" && data.toCallSessionId && state.current === data.callSessionId) call.moveTo(data.toCallSessionId);
            if (data.action === "ended" && state.current === data.callSessionId) call.hangUp("ended");
            // the call on hold ended: nothing to resume
            if (data.action === "ended" && state.held && state.held.callSessionId === data.callSessionId) call.dropHeld(state.held);
            // Move to this device: this page's leg was moved to the user's other device, which is connected now
            if (data.action === "legMoved") call.movedElsewhere(data.callSessionId, data.fromLegIds || []);
            if (data.action === "captions" && data.callSessionId === state.current) {
                // told by the signal: the media node's own "off" is often here first, and says no reason
                if (data.captions && data.captions.stoppedReason === "guardedInCall") call.captionsGuarded();
                call.loadCaptions(data.callSessionId);
            }
            if (data.action === "guestWaiting") state.lobbyNotice = { callSessionId: data.callSessionId, guestName: data.guestName || "" };
            if (data.action === "admitted" || data.action === "denied" || data.action === "ended") {
                const view = state.calls[data.callSessionId];
                const still = view && (view.participants || []).some((p) => p.admission === "waiting");
                if (!still && state.lobbyNotice && state.lobbyNotice.callSessionId === data.callSessionId) state.lobbyNotice = null;
            }
            // who calls, which need not be the host nor who began the call: somebody rings those who are not in the room's meeting
            if (data.action === "ring" && data.from && data.from.name) state.callers[data.callSessionId] = data.from.name;
            // a tab in the background shows the ring as a notification too (a closed one gets the Web Push)
            if (data.action === "ring") call.tellOutside(t("Call from") + " " + ((data.from && data.from.name) || ""), "call-" + data.callSessionId, data.callSessionId);
        },
        // A notification outside the page while its user does not see it, when they allow those: an app around the page
        // (window.moquiDesktop) shows a native one, with the call's screen as its link; the desktop client's app windows
        // leave it to the main window. The user does not see a tab in the background, or the desktop app's window unfocused
        // or hidden to the tray (its host tells it, moquiDesktop.windowSeen).
        tellOutside(title, tag, callSessionId) {
            const host = root.moquiDesktop;
            const unseen = host && typeof host.windowSeen === "function" ? !host.windowSeen() : !!(root.document && root.document.hidden);
            if (!unseen || call.inAppWindow()) return;
            try {
                if (host && host.notify) host.notify({ title, tag, link: call.callUrl(callSessionId) });
                else if (root.Notification && root.Notification.permission === "granted") new root.Notification(title, { tag });
            } catch (e) {
                /* not allowed here */
            }
        },

        // ---- ringing ----
        ring(on) {
            // the desktop client's app windows: the main window rings
            if (!on || !state.settings.ringtone || call.inAppWindow()) {
                if (call.ringtone) {
                    clearInterval(call.ringtone.timer);
                    try { call.ringtone.ctx.close(); } catch (e) { /* closed */ }
                    // music goes on after a ring that nobody answered: an answer is a call a moment later, in this tab or another
                    const sound = call.ringtone.sound;
                    if (sound) setTimeout(() => sound.release(), 3000);
                    call.ringtone = null;
                }
                return;
            }
            if (call.ringtone || !(root.AudioContext || root.webkitAudioContext)) return;
            const Ctx = root.AudioContext || root.webkitAudioContext;
            const ctx = new Ctx();
            const beep = () => {
                [0, 0.4].forEach((at) => {
                    const osc = ctx.createOscillator();
                    const gain = ctx.createGain();
                    osc.frequency.value = 440;
                    gain.gain.value = 0.08;
                    osc.connect(gain).connect(ctx.destination);
                    osc.start(ctx.currentTime + at);
                    osc.stop(ctx.currentTime + at + 0.3);
                });
            };
            beep();
            call.ringtone = { ctx, timer: setInterval(beep, 3000), sound: moqui.sound && moqui.sound.claim({ kind: "ring" }) };
        },

        // ---- the call actions ----
        // ---- W8: a browser in an end-to-end encrypted call: its device, or the notice why it cannot take part ----
        e2eeRefused(callSessionId, err) {
            const notice = { callSessionId: callSessionId || null, reasonCode: (err && err.reasonCode) || "unsupportedClient",
                message: (err && (err.message || err.errors)) || t("This browser cannot take part in an end-to-end encrypted call") };
            state.e2eeNotice = notice;
            if (moqui.notifyMessages) moqui.notifyMessages([], notice.message);
            return { reasonCode: notice.reasonCode, errors: notice.message };
        },
        // the tab this page is in, for the requests that give its user a leg; none on a page without moqui.tab
        tabOf() {
            return moqui.tab ? { tab: moqui.tab.id } : {};
        },
        // what an AbortSignal of the caller's (options.signal) stopped
        aborted(options) {
            return !!(options && options.signal && options.signal.aborted);
        },
        // A start or a join given up while it was asked: the leg it was given leaves at once, without a word, and the call
        // this page is in stays, as does one it has on hold. The leg this page has in the call already is no leg of the ask's,
        // nor is one of another page's that the server answered with (it does for a page that says no tab).
        giveUp(json, callSessionId, options) {
            call.stopStream(options && options.stream);
            const legId = json.callLegId, held = state.held;
            const had = (state.current === callSessionId && state.legId === legId) || (held && held.callSessionId === callSessionId && held.legId === legId);
            if (legId && !had && !(json.repeated && !moqui.tab)) {
                call.request("leaveCall", { callSessionId, callLegId: legId }, "POST", true, options && options.through).catch(() => null);
            }
            return { reasonCode: "aborted" };
        },
        // a request that an encrypted call takes only with the browser's device: with it when the call is known to be one,
        // and again with it when the server says so (a call this page did not know yet)
        // options: as of the join that follows (through; the rest for the main window)
        requestWithDevice(name, params, encrypted, callSessionId, options) {
            const through = options && options.through;
            const withDevice = () => moqui.callKeys ? moqui.callKeys.prepare().then((device) => call.request(name, Object.assign({}, params, device), "POST", false, through))
                : Promise.reject({ reasonCode: "unsupportedClient" });
            // refused: why; in an app window of the desktop client (elsewhere), the call's screen in its main window
            const refused = (err) => {
                if (err && err.reasonCode === "elsewhere" && callSessionId && call.canOpenInShell()) {
                    return call.toShell(callSessionId, options).then((json) => Object.assign(json, { errors: err.message || null }));
                }
                return call.e2eeRefused(callSessionId, err);
            };
            if (encrypted) return withDevice().catch(refused);
            return call.request(name, params, "POST", true, through).then((json) => {
                if (json.reasonCode === "unsupportedClient" || json.reasonCode === "noCryptoDevice") {
                    return withDevice().catch(refused);
                }
                if (json.errors && moqui.notifyMessages) moqui.notifyMessages([], json.errors);
                return json;
            });
        },
        // options (through, listenOnly, stream), as join takes them, and signal, an AbortSignal: aborted before the call is
        // joined, its leg leaves and the answer is reasonCode aborted
        startCall(params, options) {
            if (call.needsConnection()) return Promise.resolve({ reasonCode: "offline" });
            if (call.aborted(options)) return Promise.resolve(call.giveUp({}, null, options));
            const through = options && options.through;
            const encrypted = !!(params && params.requireE2ee);
            // a call whose media the main window takes is started for no tab: that window is another, and its join gets this leg
            const tab = call.takenInShell(options) ? {} : call.tabOf();
            return call.requestWithDevice("startCall", Object.assign({ idempotencyKey: "c" + Date.now() + Math.random().toString(36).slice(2) }, tab, params,
                encrypted ? { requireE2ee: "true" } : {}), encrypted, null, options).then((json) => {
                if (call.aborted(options)) return call.giveUp(json, json.callSessionId, options);
                // its media here, or from an app window of the desktop client in the main window, which joins it with this leg
                if (json.callSessionId && json.callLegId) {
                    return call.take(json.callSessionId, json.callLegId, Object.assign({ video: !params || params.video !== false }, options)).then(() => call.joined(json, options));
                }
                if (json.reasonCode === "callActive" && json.callSessionId && !through) {
                    call.asked[json.callSessionId] = !params || params.video !== false;
                    call.left.delete(json.callSessionId);
                    call.show(json.callSessionId);
                }
                // a room whose calls are end-to-end encrypted, from an app window of the desktop client: the room in its main
                // window, which holds the crypto device and makes the call
                if (json.reasonCode === "elsewhere" && params && params.chatRoomId) {
                    call.openInShell(call.appRoot() + "/Chat?chatRoomId=" + encodeURIComponent(params.chatRoomId));
                }
                return json;
            });
        },
        // options: listenOnly, as join takes it
        answer(callSessionId, video, options) {
            if (call.needsConnection()) return Promise.resolve({ reasonCode: "offline" });
            const view = state.calls[callSessionId];
            // an app window of the desktop client: the call is answered in its main window's Calls (no answer here)
            if (call.inAppWindow()) return call.toShell(callSessionId, Object.assign({ video }, options));
            return call.requestWithDevice("answerCall", Object.assign({ callSessionId }, call.tabOf()), !!(view && view.e2ee), callSessionId).then((json) => {
                if (!json.callLegId) return json;
                call.show(callSessionId);
                return call.join(callSessionId, json.callLegId, Object.assign({ video: video !== false }, options)).then(() => json);
            });
        },
        decline(callSessionId) {
            if (call.needsConnection()) return Promise.resolve({ reasonCode: "offline" });
            return call.request("declineCall", { callSessionId });
        },
        // options, as join takes them, and signal as startCall's. The tab's own leg is answered again (a reload); in the call
        // with another tab, this one is a leg beside it
        joinCall(callSessionId, options) {
            if (call.needsConnection()) return Promise.resolve({ reasonCode: "offline" });
            if (call.aborted(options)) return Promise.resolve(call.giveUp({}, callSessionId, options));
            if (call.takenInShell(options)) return call.toShell(callSessionId, options);
            const view = state.calls[callSessionId];
            return call.requestWithDevice("joinCall", Object.assign({ callSessionId }, call.tabOf()), !!(view && view.e2ee), callSessionId, options).then((json) => {
                if (call.aborted(options)) return call.giveUp(json, callSessionId, options);
                if (json.callLegId) return call.join(callSessionId, json.callLegId, options || {}).then(() => call.joined(json, options));
                return json;
            });
        },
        joined(json, options) {
            return call.aborted(options) && state.legId !== json.callLegId ? { reasonCode: "aborted" } : json;
        },
        // Join here too: a leg of this tab's beside the user's others in the call, with the microphone and the camera off
        joinHereToo(callSessionId, options) {
            return call.joinCall(callSessionId, Object.assign({}, options, { listenOnly: true, video: false, stream: null }));
        },
        leave() {
            const id = state.current;
            const leg = state.legId;
            if (!id) return Promise.resolve({});
            call.send({ rtc: "leave", callSessionId: id, callLegId: leg, id: call.nextId++ });
            call.hangUp("left");
            return call.request("leaveCall", { callSessionId: id, callLegId: leg });
        },
        endForAll() {
            const id = state.current;
            if (!id) return Promise.resolve({});
            call.hangUp("ended");
            return call.request("endCall", { callSessionId: id });
        },
        open(callSessionId, confirmed) {
            if (!confirmed && state.sharing && state.capture?.ownTab && moqui.confirmAction) {
                moqui.confirmAction(t("Opening the call on the tab you share can show the call inside itself. Open it?"))
                    .then(ok => { if (ok) call.open(callSessionId,true); });
                return;
            }
            // the main window's, but for a call this page is in
            if (call.inAppWindow() && state.current !== callSessionId) { call.toShell(callSessionId); return; }
            if (state.panel === callSessionId) state.panel = null;
            if (call.vm && call.vm.setUrl) call.vm.setUrl(call.callUrl(callSessionId));
        },

        // ==== The call's flow and screen (plans/archive/Comms-Messaging.md §8.3 items 1-7, phase 4) ====

        // ---- where a call shows: the side panel beside the screen on a desktop, the call screen (full screen) on a phone ----
        wide() {
            return (root.innerWidth || 0) >= 1024;
        },
        show(callSessionId) {
            // the main window's, but for a call this page is in
            if (call.inAppWindow() && state.current !== callSessionId) { call.toShell(callSessionId); return; }
            const vm = call.vm || {};
            const list = vm.currentPathList || [];
            const onScreen = list[list.length - 1] === "Call" && String((vm.currentParameters || {}).callSessionId || "") === callSessionId;
            if (call.wide() && !onScreen) state.panel = callSessionId;
            else call.open(callSessionId);
        },
        closePanel() {
            state.panel = null;
        },
        narrowed() {
            if (state.panel && !call.wide()) call.closePanel();
        },
        // the call's screen left for the one before it (the call goes on in the floating window)
        minimize() {
            state.panel = null;
            const vm = call.vm || {};
            const list = vm.currentPathList || [];
            if (list[list.length - 1] !== "Call") return;
            if (root.history && root.history.length > 1) root.history.back();
            else if (vm.setUrl) vm.setUrl(call.appRoot() + "/Home");
        },

        // ---- voice to video and back (item 3): the camera's track added to the call, or taken out; no new call ----
        hasVideo() {
            const stream = state.localStream;
            return !!(stream && stream.getVideoTracks().some((track) => track.readyState !== "ended"));
        },
        hasAudio() {
            const stream = state.localStream;
            return !!(stream && stream.getAudioTracks().some((track) => track.readyState !== "ended"));
        },
        // A microphone or camera turned on in the call: asked for, and put into the same connection once an offer that is out
        // (the join's) is answered. A second press while the browser asks is the first one's; what comes after its call is
        // over, or beside one that is there by then, goes off. put(track) sends it; refused: what is said without it.
        asking: {},
        openDevice(kind, put, refused) {
            const media = root.navigator.mediaDevices;
            const id = state.current;
            if (call.asking[kind] && call.asking[kind].id === id) return call.asking[kind].promise;
            const asking = (call.asking[kind] = { id });
            const settled = async (left) => (left && state.current === id && (!call.pc || call.pendingOffer)
                ? new Promise((resolve) => setTimeout(resolve, 50)).then(() => settled(left - 1)) : null);
            asking.promise = media.getUserMedia({ [kind]: call.constraints(kind === "video")[kind] }).then((stream) => settled(200).then(() => {
                const track = stream.getTracks()[0];
                if (!track || !call.pc || call.asking[kind] !== asking || state.current !== id || (kind === "video" ? call.hasVideo() : call.hasAudio())) {
                    return call.stopStream(stream);
                }
                return put(track, id);
            }), () => {
                if (state.current === id) state.error = refused;
                return false;
            }).finally(() => { if (call.asking[kind] === asking) delete call.asking[kind]; });
            return asking.promise;
        },
        // The microphone of whoever joined to listen (join's listenOnly), asked for now and on; one there already is
        // unmuted. False when there is none, or the user does not let the page have it.
        addAudio() {
            const media = root.navigator && root.navigator.mediaDevices;
            if (!state.current || !media || !media.getUserMedia) return Promise.resolve(false);
            if (call.hasAudio()) {
                if (state.muted) call.toggleMute();
                return Promise.resolve(true);
            }
            return call.openDevice("audio", (track, id) => {
                call.setTracks([track].concat(state.localStream ? state.localStream.getVideoTracks() : []));
                const tx = call.pc.addTransceiver(track, { direction: "sendonly", streams: [state.localStream] });
                call.audioCodecs(tx, id);
                if (call.keysOn(id)) moqui.callKeys.attachSender(tx.sender, "audio");
                Object.assign(state, { listenOnly: false, muted: false, error: "" });
                call.applyMic();
                call.listDevices();
                call.sendMute();
                return call.renegotiate("microphone", tx);
            }, t("The microphone could not be opened: check that this site may use it."));
        },
        // the page's stream with its tracks now (a new object, so the self view shows the change)
        setTracks(tracks) {
            state.localStream = tracks.length && root.MediaStream ? new root.MediaStream(tracks) : null;
        },
        addVideo() {
            const media = root.navigator && root.navigator.mediaDevices;
            // a join with devices of its own opens the camera itself; one to listen waits for its connection
            if (!state.current || (!call.pc && !state.listenOnly) || !media || !media.getUserMedia) return Promise.resolve(false);
            if (call.hasVideo()) {
                if (state.cameraOff) call.toggleCamera();
                return Promise.resolve(true);
            }
            return call.openDevice("video", (track, id) => {
                const audio = state.localStream ? state.localStream.getAudioTracks() : [];
                call.setTracks(audio.concat([track]));
                const reuse = call.cameraTx && call.cameraTx.currentDirection !== "stopped" ? call.cameraTx : null;
                if (reuse) {
                    reuse.direction = "sendonly";
                    reuse.sender.replaceTrack(track);
                } else {
                    call.cameraTx = call.pc.addTransceiver(track, call.direct ? { direction: "sendonly", streams: [state.localStream] }
                        : { direction: "sendonly", streams: [state.localStream], sendEncodings: LAYERS });
                    if (call.keysOn(id)) moqui.callKeys.attachSender(call.cameraTx.sender, "video");
                }
                Object.assign(state, { audioOnly: false, cameraOff: false, videoPrompt: null });
                call.listDevices();
                call.sendMute();
                return call.renegotiate("camera", call.cameraTx);
            }, t("The camera could not be opened: check that this site may use it."));
        },
        dropVideo() {
            const stream = state.localStream;
            if (!stream || !call.hasVideo()) return Promise.resolve(false);
            stream.getVideoTracks().forEach((track) => track.stop());
            call.setTracks(stream.getAudioTracks());
            if (call.cameraTx) {
                call.cameraTx.sender.replaceTrack(null);
                call.cameraTx.direction = "inactive";
            }
            Object.assign(state, { audioOnly: true, cameraOff: false, videoPrompt: null });
            call.send({ rtc: "mute", callSessionId: state.current, callLegId: state.legId, audioMuted: state.muted, cameraOff: true });
            return call.renegotiate(null);
        },
        toggleVideo() {
            const id = state.current;
            return (call.hasVideo() && !state.cameraOff ? call.dropVideo() : call.addVideo()).then((done) => {
                // the mobile app's native call: its default route and picture-in-picture follow the call's kind
                if (id && state.current === id) call.hostCallState(id, call.hasVideo() && !state.cameraOff ? "video" : "voice");
                return done;
            });
        },

        // ---- the mobile app's native call (plans/archive/Comms-Messaging.md §8.3 items 4, 5, 7) ----
        // its audio route and routes (the host tells each change; the speaker button chooses)
        setHostAudio(audio) {
            state.hostAudio = audio && Array.isArray(audio.routes) ? { route: audio.route || null, routes: audio.routes.slice() } : null;
        },
        hostRoutes() {
            const host = root.moquiDesktop;
            return host && typeof host.callAudioRoute === "function" && state.hostAudio && state.hostAudio.routes.length > 1 ? state.hostAudio.routes : [];
        },
        chooseHostRoute(route) {
            const host = root.moquiDesktop;
            if (!host || typeof host.callAudioRoute !== "function") return Promise.resolve(false);
            return Promise.resolve(host.callAudioRoute(route)).then((asked) => {
                if (asked && state.hostAudio) state.hostAudio = Object.assign({}, state.hostAudio, { route });
                return !!asked;
            }, () => false);
        },
        // the app in picture-in-picture: the call screen shows only its video
        setHostPip(on) {
            state.hostPip = !!on;
        },
        // Telecom holds the call or takes it off hold (another call, a watch, a car): the page does it, and says so back
        // A call already on hold is not overwritten: the page holds one call at a time, so Telecom's hold of the call this
        // page is in, with another on hold, is refused (the call goes on); a hold on its way answers once.
        hostHold(callSessionId, hold) {
            if (hold && state.current === callSessionId) {
                if (state.held && state.held.callSessionId !== callSessionId && !(call.holding && call.holding.callSessionId === callSessionId)) {
                    return Promise.resolve(null);
                }
                return call.hold();
            }
            if (!hold && state.held && state.held.callSessionId === callSessionId) return call.resume();
            return Promise.resolve(null);
        },
        // Telecom's mute (a car, a watch, a headset's button): the page's microphone follows. It opens none: Telecom tells
        // its state by itself too, and whoever joined to listen turned nothing on.
        setHostMute(muted) {
            if (!state.current || state.listenOnly || !!state.muted === !!muted) return;
            call.toggleMute();
        },
        // The other side's video came or went: a prompt, not a new call. "on": they turned theirs on and this page sends
        // none; "off": they turned theirs off and this page still sends.
        // Only in a call of two, only for a change the other person made: not the first moments of a leg (a late joiner,
        // the other's new leg after a move), and not their hold (its mute comes before the call's held push, so the
        // prompt waits a moment and looks again). A group call asks nothing.
        timing: { settle: 3000, promptWait: 1500 },
        noteVideo(legId) {
            const remote = state.remotes[legId];
            if (!remote || !remote.stream) return;
            const shown = !!remote.stream.getVideoTracks().some((track) => track.readyState !== "ended") && !remote.cameraOff;
            const now = Date.now();
            if (!remote.firstSeen) remote.firstSeen = now;
            if (remote.videoShown == null || now - remote.firstSeen < call.timing.settle) {
                remote.videoShown = shown;
                return;
            }
            if (shown === remote.videoShown) return;
            remote.videoShown = shown;
            if (!state.current || state.phase === "joining" || !call.oneToOne()) return;
            clearTimeout(remote.promptTimer);
            remote.promptTimer = setTimeout(() => call.promptVideo(legId, shown), call.timing.promptWait);
        },
        promptVideo(legId, shown) {
            const remote = state.remotes[legId];
            if (!remote || remote.videoShown !== shown || !state.current || !call.oneToOne() || call.legHeld(legId)) return;
            const mine = call.hasVideo() && !state.cameraOff;
            if (shown && !mine) state.videoPrompt = { legId, name: remote.name, on: true };
            else if (!shown && mine) state.videoPrompt = { legId, name: remote.name, on: false };
            else if (state.videoPrompt && state.videoPrompt.legId === legId) state.videoPrompt = null;
        },
        // a call of two: one other leg here, one other person in it, and neither of them there with two tabs
        oneToOne() {
            const view = state.calls[state.current];
            const others = view ? (view.participants || []).filter((p) => p.userId !== call.me && p.inCall).length : 1;
            const legs = Object.keys(state.remotes);
            return legs.length === 1 && others <= 1 && !call.isOwnLeg(legs[0]);
        },
        legHeld(legId) {
            const view = state.calls[state.current];
            return !!view && (view.participants || []).some((p) => (p.legs || []).some((l) => l.callLegId === legId) && (p.onHold || (p.legs || []).some((l) => l.callLegId === legId && l.held)));
        },
        answerPrompt(yes) {
            const prompt = state.videoPrompt;
            state.videoPrompt = null;
            if (!prompt || !yes) return Promise.resolve(false);
            return prompt.on ? call.addVideo() : call.dropVideo();
        },
        // the other camera: the next camera this browser has, else the phone's other side (facingMode); no renegotiation
        flipCamera() {
            const media = root.navigator && root.navigator.mediaDevices;
            const stream = state.localStream;
            const old = stream && stream.getVideoTracks()[0];
            if (!old || !call.cameraTx || !media) return Promise.resolve(false);
            const cams = state.cameras;
            let video;
            if (cams.length > 1) {
                const now = old.getSettings ? old.getSettings().deviceId : null;
                const at = cams.findIndex((d) => d.deviceId === now);
                video = { deviceId: { exact: cams[(at + 1) % cams.length].deviceId } };
            } else {
                state.facing = state.facing === "user" ? "environment" : "user";
                video = { facingMode: state.facing };
            }
            const tx = call.cameraTx;
            // the call over, or its camera taken out or changed, while the browser asked or opened it: not this camera's call
            const over = () => call.cameraTx !== tx || state.localStream !== stream;
            return media.getUserMedia({ video }).then((got) => {
                const track = got.getVideoTracks()[0];
                if (!track || over()) return call.stopStream(got);
                return tx.sender.replaceTrack(track).then(() => {
                    if (over()) return call.stopStream(got);
                    old.stop();
                    track.enabled = !state.cameraOff;
                    call.setTracks(stream.getAudioTracks().concat([track]));
                    return true;
                }, () => call.stopStream(got));
            }, () => false);
        },
        // the microphones, cameras and speakers this browser has (for the speaker and flip buttons), once media is open
        listDevices() {
            const media = root.navigator && root.navigator.mediaDevices;
            if (!media || !media.enumerateDevices) return Promise.resolve();
            return media.enumerateDevices().then((list) => {
                state.outputs = list.filter((d) => d.kind === "audiooutput" && d.deviceId);
                state.cameras = list.filter((d) => d.kind === "videoinput" && d.deviceId);
            }, () => null);
        },
        canChooseOutput() {
            return !!(root.HTMLMediaElement && root.HTMLMediaElement.prototype && "setSinkId" in root.HTMLMediaElement.prototype) && state.outputs.length > 1;
        },
        chooseOutput(deviceId) {
            call.saveSettings({ audioOut: deviceId || "" });
        },

        // ---- Move to this device (item 6) ----
        // the user's legs in a call answered on other devices or tabs, with their sockets open there (live)
        legsElsewhere(view) {
            if (!view || view.status === "ended" || view.myLegStatus !== "answered" || view.callSessionId === state.current) return [];
            // the call this page holds (call waiting) is resumed, not moved
            if (state.held && state.held.callSessionId === view.callSessionId) return [];
            // nor is one that this tab has a leg in: it was loaded again, and joins with that
            if (call.legHere(view)) return [];
            const legs = (view.participants || []).flatMap((p) => (p.userId === call.me ? p.legs || [] : []));
            return legs.filter((leg) => leg.status === "answered" && leg.live && leg.type !== "screen" && leg.type !== "browser");
        },
        legElsewhere(view) {
            return call.legsElsewhere(view).length > 0;
        },
        // the leg this page has in the call, or had before it was loaded again; that is known only where the view tells the
        // user's tabs apart
        legHere(view) {
            const legs = ((view && view.participants) || []).flatMap((p) => (call.me && p.userId === call.me ? p.legs || [] : [])).filter((leg) => leg.status === "answered");
            if (view && view.callSessionId === state.current) return legs.find((leg) => leg.callLegId === state.legId) || null;
            return (moqui.tab && legs.find((leg) => leg.tab === moqui.tab.label)) || null;
        },
        // A new leg here (move#Call; options as join's, fromLegId: which of the user's it moves from, and signal as startCall's); the other device's
        // leaves once this one's media is connected, so the other side hears no gap, and stays when the move was given up. A call on the direct path stays on it: this page connects to the other person's page, which keeps
        // its connection to the old leg until this one's media is connected (directMoveTo); if they do not connect, the
        // call goes to the media server (toRelay).
        moveHere(callSessionId, options) {
            if (call.needsConnection()) return Promise.resolve({ reasonCode: "offline" });
            if (call.aborted(options)) return Promise.resolve(call.giveUp({}, callSessionId, options));
            if (call.takenInShell(options)) return call.toShell(callSessionId, options);
            const view = state.calls[callSessionId];
            const video = options && options.video != null ? options.video : !!(view && view.video);
            state.movedAway = null;
            return call.requestWithDevice("moveCall", Object.assign({ callSessionId }, call.tabOf(), options && options.fromLegId ? { fromLegId: options.fromLegId } : {}), !!(view && view.e2ee), callSessionId, options).then((json) => {
                if (call.aborted(options)) return call.giveUp(json, callSessionId, options);
                if (!json.callLegId) return json;
                return call.take(callSessionId, json.callLegId, Object.assign({}, options, { video })).then(() => call.joined(json, options));
            });
        },
        // the push that this page's leg moved: its media stops (the server closed the leg; nothing to leave)
        movedElsewhere(callSessionId, fromLegIds) {
            const mine = state.current === callSessionId && fromLegIds.includes(state.legId);
            const last = call.lastLeg && call.lastLeg.callSessionId === callSessionId && fromLegIds.includes(call.lastLeg.legId);
            // the call on hold here was taken to another device: it is held here no more
            const held = state.held && state.held.callSessionId === callSessionId && fromLegIds.includes(state.held.legId);
            if (held) call.dropHeld(state.held);
            if (!mine && !last && !held) return;
            if (mine) call.hangUp("moved");
            state.movedAway = { callSessionId };
        },

        // whether the user is in a call that this page has no media for (after a reload, from another tab or device), nor on hold
        inWithoutThis(view) {
            return !!view && view.status !== "ended" && view.myLegStatus === "answered" && view.callSessionId !== state.current &&
                !(state.held && state.held.callSessionId === view.callSessionId);
        },
        // Leave from a page that is not in the call: with this tab's leg, else with all of the user's
        leaveElsewhere(view) {
            const here = call.legHere(view);
            const mine = (view.participants || []).flatMap((p) => (p.userId === call.me ? p.legs || [] : []))
                .filter((leg) => leg.status === "answered" && leg.type !== "screen" && leg.type !== "browser");
            const legs = here ? [here] : mine;
            if (legs.length < 2 && !here) return call.request("leaveCall", { callSessionId: view.callSessionId });
            return legs.reduce((after, leg) => after.then(() => call.request("leaveCall", { callSessionId: view.callSessionId, callLegId: leg.callLegId })), Promise.resolve());
        },

        // ---- call waiting (item 7): hold and answer, end and answer, decline with a quick text ----
        // This page's call goes on hold (hold#OwnLeg): once the server has it on hold its media stops here, its leg stays
        // in the call (the server keeps a held leg without its socket for half an hour), and the others hear it is held.
        // Resolves to the held call, or null when it was not put on hold (the call goes on, and the page says why).
        hold() {
            const id = state.current;
            const legId = state.legId;
            if (!id) return Promise.resolve(null);
            // one hold at a time: a second ask while one is on its way (Telecom's hold and the page's Hold and answer at
            // once) gets the same answer
            if (call.holding && call.holding.callSessionId === id) return call.holding.promise;
            // a hold that never settles (no answer from the server) gives up, so the next ask is not stuck on it
            const gaveUp = new Promise((resolve) => setTimeout(() => resolve(null), call.HOLD_WAIT_MS));
            const promise = Promise.race([call.holdNow(id, legId), gaveUp])
                .finally(() => { if (call.holding && call.holding.promise === promise) call.holding = null; });
            call.holding = { callSessionId: id, promise };
            return promise;
        },
        holding: null,
        HOLD_WAIT_MS: 15000,
        // the call on hold is no longer this page's (it ended, moved, or was left): the mobile app's native call on hold
        // ends with it
        dropHeld(held) {
            if (!held) return;
            if (state.held === held) state.held = null;
            call.hostCallState(held.callSessionId, "left");
        },
        holdNow(id, legId) {
            const video = call.hasVideo() && !state.cameraOff;
            const { listenOnly, muted } = state;
            const view = state.calls[id];
            const name = call.nameOfCall(view);
            const failed = () => {
                if (moqui.notifyMessages) moqui.notifyMessages([{ type: "warning", message: t("The call could not be put on hold: it goes on") }]);
                return null;
            };
            return call.request("holdOwnLeg", { callSessionId: id, callLegId: legId, held: "true" }, "POST", true).then((json) => {
                if (json.reasonCode || json.errors || state.current !== id) return failed();
                call.send({ rtc: "mute", callSessionId: id, callLegId: legId, audioMuted: true, cameraOff: true });
                call.hangUp("held");
                state.held = { callSessionId: id, legId, video, name, listenOnly, muted };
                return state.held;
            }, failed);
        },
        // the call on hold back here; the one this page is in goes on hold in its place (a swap)
        // The held leg is checked first (it may have ended, or moved to another device); the call this page is in is
        // held only then, and kept when that hold is refused. The microphone comes back as it was, muted or on.
        resume() {
            const held = state.held;
            if (!held) return Promise.resolve(null);
            return call.request("callState", { callSessionId: held.callSessionId }, "GET", true).then((json) => {
                const view = json.call;
                const leg = view && (view.participants || []).flatMap((p) => (p.userId === call.me ? p.legs || [] : [])).find((l) => l.callLegId === held.legId);
                if (!view || view.status === "ended" || !leg || leg.status !== "answered") {
                    call.dropHeld(held);
                    if (moqui.notifyMessages) moqui.notifyMessages([{ type: "info", message: t("The call on hold has ended or moved to another device") }]);
                    return null;
                }
                const swap = state.current ? call.hold() : Promise.resolve(true);
                return swap.then((ok) => {
                    if (!ok) return null;
                    if (state.held === held) state.held = null;
                    if (held.found) return call.moveHere(held.callSessionId, { video: held.video, fromLegId: held.legId, through: call.paths[held.callSessionId] });
                    return call.take(held.callSessionId, held.legId, { video: held.video, listenOnly: held.listenOnly, muted: held.muted,
                        through: call.paths[held.callSessionId] });
                });
            }, () => null);
        },
        // the second call is answered only once the first is on hold
        holdAndAnswer(callSessionId, video) {
            return call.hold().then((held) => {
                if (held) return call.answer(callSessionId, video);
                if (moqui.notifyMessages) moqui.notifyMessages([{ type: "warning", message: t("The other call was not answered: this one could not be put on hold") }]);
                return { reasonCode: "notHeld" };
            });
        },
        endAndAnswer(callSessionId, video) {
            return call.leave().then(() => call.answer(callSessionId, video));
        },
        // the held call left from its banner
        leaveHeld() {
            const held = state.held;
            if (!held) return Promise.resolve({});
            call.dropHeld(held);
            call.send({ rtc: "leave", callSessionId: held.callSessionId, callLegId: held.legId, id: call.nextId++ });
            return call.request("leaveCall", { callSessionId: held.callSessionId, callLegId: held.legId });
        },
        quickTexts() {
            return [t("Can't talk now. I'll call you back."), t("I'm in a call. I'll call you back soon."), t("Can you text me instead?")];
        },
        chatBase() {
            return "/apps" + call.appRoot().replace(/^\/qapps/, "") + "/Chat";
        },
        // Decline, then a chat message to the caller in their direct room with the user: the call's own room for a direct
        // call, else that room made or found. An encrypted room's message is encrypted here (moqui.chat.sealMessage), as
        // every message there; a page that cannot encrypt sends nothing to it.
        declineWithText(callSessionId, text) {
            const view = state.calls[callSessionId];
            const body = String(text || "").trim();
            return call.decline(callSessionId).then((declined) => {
                // a phone caller has no chat room: nothing is sent, and the page says so
                if (view && view.kind === "phone") {
                    if (moqui.notifyMessages) moqui.notifyMessages([{ type: "info", message: t("Declined. A phone caller gets no chat message: text them from Calls if you want to.") }]);
                    return Object.assign({}, declined, { texted: false });
                }
                const callerId = view && (view.startedByUserId || ((view.participants || []).find((p) => p.role === "host") || {}).userId);
                if (!body || !callerId || callerId === call.me) return declined;
                return call.textTo(view.kind === "direct" ? view.chatRoomId : null, callerId, body).then((sent) => Object.assign({}, declined, { texted: sent }));
            });
        },
        textTo(chatRoomId, userId, text) {
            const base = call.chatBase();
            // a page that cannot encrypt (no crypto, or a desktop app window) asks for the plain direct room, so no encrypted
            // room is made that it cannot write in (plans/archive/Comms-Messaging.md §6.5); one that can takes the default
            const canSeal = !!(moqui.chat && moqui.chat.sealMessage && moqui.crypto && !(moqui.crypto.elsewhere && moqui.crypto.elsewhere()));
            const roomOf = chatRoomId ? Promise.resolve(chatRoomId)
                : moqui.request(base + "/createDirect", { method: "POST", params: canSeal ? { userIds: userId } : { userIds: userId, encrypted: "false" } })
                    .then((r) => (r.json || {}).chatRoomId || null);
            const failed = () => {
                if (moqui.notifyMessages) moqui.notifyMessages([{ type: "warning", message: t("The message to the caller was not sent") }]);
                return false;
            };
            return roomOf.then((roomId) => {
                if (!roomId) return failed();
                return moqui.request(base + "/room", { params: { chatRoomId: roomId } }).then((r) => {
                    const json = r.json || {};
                    const html = moqui.chat && moqui.chat.escapeHtml ? moqui.chat.escapeHtml(text) : String(text).replace(/&/g, "&amp;").replace(/</g, "&lt;");
                    const url = base + "/send";
                    const send = (params, sealed) => moqui.chat && moqui.chat.send ? moqui.chat.send({ chatRoomId: roomId, url, params, text: sealed ? "" : text, sealed })
                        : moqui.request(url, { method: "POST", params: Object.assign({ chatRoomId: roomId }, params) });
                    if (!(json.room && json.room.encrypted)) return send({ body: html }, false);
                    if (!moqui.chat || !moqui.chat.sealMessage || !moqui.crypto) return failed();
                    const memberIds = (json.memberList || []).map((m) => m.userId).filter((id) => id);
                    return moqui.chat.sealMessage(roomId, memberIds, html, []).then((sealed) => send(sealed, true));
                });
            }).then((outcome) => !!outcome && !(outcome && outcome.failed), failed);
        },

        // ---- picture-in-picture (item 4): a small call window over other windows (Document Picture-in-Picture), else
        // the floating window in the page (the call's screen left; m-call-dock's LiveCall window) ----
        openPip() {
            if (!state.current) return Promise.resolve(false);
            const dpip = root.documentPictureInPicture;
            if (!dpip || typeof dpip.requestWindow !== "function") {
                call.minimize();
                return Promise.resolve(false);
            }
            if (call.pipWindow) {
                try { call.pipWindow.focus(); } catch (e) { /* closed */ }
                return Promise.resolve(true);
            }
            return dpip.requestWindow({ width: 320, height: 240 }).then((win) => { call.fillPip(win); return true; }, () => {
                call.minimize();
                return false;
            });
        },
        closePip() {
            if (call.pipWindow) {
                try { call.pipWindow.close(); } catch (e) { /* closed */ }
            }
        },
        // the window's own small page: the speaker's video (or their name), mute, camera and leave; kept current from the store
        fillPip(win) {
            const doc = win.document;
            doc.title = t("Call");
            const style = doc.createElement("style");
            style.textContent = "html,body{margin:0;height:100%;background:#111;color:#fff;font:14px system-ui,sans-serif;overflow:hidden}" +
                ".stage{position:absolute;inset:0 0 48px 0;display:flex;align-items:center;justify-content:center}" +
                "video{width:100%;height:100%;object-fit:cover}.name{position:absolute;left:8px;bottom:4px;font-size:12px;text-shadow:0 0 4px #000}" +
                ".bar{position:absolute;left:0;right:0;bottom:0;height:48px;display:flex;gap:8px;align-items:center;justify-content:center}" +
                "button{border:0;border-radius:18px;padding:6px 12px;background:#444;color:#fff;font:inherit;cursor:pointer}" +
                "button.on{background:#c62828}button.leave{background:#c62828}";
            doc.head.appendChild(style);
            const stage = doc.createElement("div");
            stage.className = "stage";
            const video = doc.createElement("video");
            video.autoplay = true;
            video.muted = true;
            video.playsInline = true;
            const big = doc.createElement("div");
            const name = doc.createElement("div");
            name.className = "name";
            stage.append(video, big, name);
            const bar = doc.createElement("div");
            bar.className = "bar";
            const button = (label, act, cls) => {
                const b = doc.createElement("button");
                b.textContent = label;
                if (cls) b.className = cls;
                b.addEventListener("click", act);
                bar.appendChild(b);
                return b;
            };
            const mute = button(t("Mute"), () => call.toggleMute());
            const camera = button(t("Video"), () => call.toggleVideo());
            button(t("Leave"), () => call.leave(), "leave");
            doc.body.append(stage, bar);
            call.pipWindow = win;
            state.pip = "window";
            const update = () => {
                if (!state.current) { try { win.close(); } catch (e) { /* closed */ } return; }
                const remotes = Object.values(state.remotes);
                const seen = (r) => r.stream && r.stream.getVideoTracks().length && !r.cameraOff;
                const main = remotes.find((r) => r.screen) || remotes.find((r) => r.legId === state.speaker && seen(r)) || remotes.find(seen) || null;
                const stream = main ? main.screen || main.stream : null;
                if (video.srcObject !== stream) video.srcObject = stream;
                video.style.display = stream ? "" : "none";
                const view = state.calls[state.current];
                big.textContent = stream ? "" : call.nameOfCall(view);
                name.textContent = main ? main.name : "";
                mute.textContent = state.muted ? t("Unmute") : t("Mute");
                mute.className = state.muted ? "on" : "";
                camera.textContent = call.hasVideo() && !state.cameraOff ? t("Stop video") : t("Video");
            };
            update();
            const timer = setInterval(update, 500);
            win.addEventListener("pagehide", () => {
                clearInterval(timer);
                if (call.pipWindow === win) call.pipWindow = null;
                state.pip = null;
            });
        },
        // Chrome's automatic picture-in-picture for a call when the user leaves its tab (the Media Session action)
        offerAutoPip() {
            const session = root.navigator && root.navigator.mediaSession;
            if (!session || !session.setActionHandler || !root.documentPictureInPicture) return;
            try { session.setActionHandler("enterpictureinpicture", () => { call.openPip(); }); } catch (e) { /* not this browser */ }
        },

        // ---- V5: call-context, a merge's move, and the call actions of m-call-actions ----
        loadContext(callSessionId) {
            if (call.guest || !callSessionId) return Promise.resolve(null);
            state.contextOf[callSessionId] = null;
            return call.request("callContext", { callSessionId }, "GET").then((json) => {
                state.contextOf[callSessionId] = json && !json.reasonCode ? json : null;
                return json;
            }, () => null);
        },
        moveTo(toCallSessionId) {
            if (!state.current) return Promise.resolve();
            // the call screen of the old call shows the new one
            const vm = call.vm || {};
            const list = vm.currentPathList || [];
            const onScreen = list[list.length - 1] === "Call" && (vm.currentParameters || {}).callSessionId === state.current;
            // W8: the keys of the old call are not the new one's (connectWith takes no media of an encrypted call without them)
            if (moqui.callKeys && moqui.callKeys.state.active && moqui.callKeys.state.callSessionId !== toCallSessionId) moqui.callKeys.end();
            if (call.paths[state.current]) call.keepPath(toCallSessionId, call.paths[state.current], state.without[state.current]);
            state.volumes[toCallSessionId] = Object.assign({}, state.volumes[toCallSessionId], state.volumes[state.current]);
            state.mergedTo[state.current] = toCallSessionId;
            state.current = toCallSessionId;
            state.remotes = {};
            state.agents = {};
            state.looks = [];
            state.lookOff = false;
            call.trackSources = {};
            call.tracks = {};
            state.phase = "joining";
            if (onScreen) call.open(toCallSessionId);
            return call.connect(state.localStream).catch((err) => (state.error = String((err && err.message) || err)));
        },
        // about: the call, where the params do not name it
        callAction(name, params, about) {
            return call.request(name, params, "POST", false, about ? call.base(about) : null).then((json) => {
                if (json.call) call.remember(json.call);
                return json;
            });
        },

        // ---- recording (W5): the policy, the call's recording and this leg's notice; a guest asks with its credential ----
        recordingRequest(name, params, method) {
            if (call.guest && call.guest.recording) return Promise.resolve(call.guest.recording(name));
            return call.request(name, params, method);
        },
        noteRecording(callSessionId, json) {
            if (!callSessionId || !json) return;
            const was = state.recordingOf[callSessionId] || {};
            state.recordingOf[callSessionId] = Object.assign({}, was, {
                enabled: json.enabled != null ? !!json.enabled : !!was.enabled,
                ackRequired: json.ackRequired != null ? !!json.ackRequired : !!was.ackRequired,
                canRecord: json.canRecord != null ? !!json.canRecord : !!was.canRecord,
                recording: json.recording !== undefined ? json.recording : was.recording || null,
                myConsent: json.myConsent !== undefined ? json.myConsent : was.myConsent || null
            });
        },
        loadRecording(callSessionId) {
            if (!callSessionId) return Promise.resolve({});
            return call.recordingRequest("recordingState", { callSessionId }, "GET").then((json) => {
                if (json && !json.reasonCode) call.noteRecording(callSessionId, json);
                return json || {};
            }, () => ({}));
        },
        // the host's startRecording, stopRecording, pauseRecording, resumeRecording; anyone's ackRecording or
        // withdrawRecording; then the state again (this leg's notice changed)
        recordingAction(callSessionId, name) {
            const rec = state.recordingOf[callSessionId] || {};
            const params = { callSessionId, callRecordingId: rec.recording ? rec.recording.callRecordingId : null };
            return call.recordingRequest(name, params).then(() => call.loadRecording(callSessionId));
        },
        // the media node's recording frame, to every leg and again to one that joins late
        recordingFrame(frame) {
            const id = frame.callSessionId;
            const going = frame.state === "recording" || frame.state === "paused";
            const was = state.recordingOf[id] || {};
            // the last frame's id too: the state a guest is answered with has none
            const known = was.recording && [was.frameId, was.recording.callRecordingId].includes(frame.callRecordingId);
            call.noteRecording(id, { recording: going ? { callRecordingId: frame.callRecordingId, state: frame.state, pauseReason: frame.pauseReason || null,
                kind: frame.kind || null, ackRequired: !!frame.ackRequired } : null });
            state.recordingOf[id].failed = frame.state === "failed";
            state.recordingOf[id].frameId = frame.callRecordingId;
            // a new recording: this leg's notice is new too
            if (going && !known) call.loadRecording(id);
        },

        // ---- the media ----
        send(frame) {
            if (call.guest) {
                call.guest.send(frame);
                return;
            }
            const client = call.vm && call.vm.notificationClient;
            if (client) client.send(frame);
        },
        constraints(video) {
            const s = state.settings;
            return {
                audio: s.audioIn ? { deviceId: { exact: s.audioIn } } : true,
                video: video ? (s.videoIn ? { deviceId: { exact: s.videoIn } } : { width: 1280, height: 720 }) : false
            };
        },
        // a stream that came once its call was over, or that another took the place of: its camera and microphone go off
        stopStream(stream) {
            if (stream && stream !== state.localStream) stream.getTracks().forEach((track) => track.stop());
            return false;
        },
        getMedia(video) {
            const media = root.navigator && root.navigator.mediaDevices;
            if (!media || !media.getUserMedia) return Promise.resolve(null);
            return media.getUserMedia(call.constraints(video)).catch(() =>
                // no camera, or no permission for it: audio only
                (video ? media.getUserMedia(call.constraints(false)) : Promise.reject(new Error("no media"))).then(
                    (stream) => { state.audioOnly = true; return stream; },
                    () => null
                )
            );
        },

        // the camera alone, for the preview of one who joins to listen; null without one, or without the permission
        getCamera() {
            const media = root.navigator && root.navigator.mediaDevices;
            if (!media || !media.getUserMedia) return Promise.resolve(null);
            return media.getUserMedia({ video: call.constraints(true).video }).catch(() => null);
        },

        // Joins the media of a call with the user's leg in it: the camera and microphone, the offer, and the socket's frames.
        // options: video (false: no camera), stream (one already open, a lobby's), muted (the microphone starts off), through
        // (the base path of the transitions that every request about this call takes until it ends, in place of the Comms
        // app's), without (the names of those that this path has not, whose controls no window of the call offers), signal (an AbortSignal: aborted before its media is connected, this page leaves), and listenOnly: no device is
        // asked for and none is missed, until the user turns one on (addAudio, addVideo).
        join(callSessionId, legId, options) {
            const through = call.pathOf(options.through);
            // another call this page is in (not one on hold): left, so its leg does not stay in it
            if (state.current && state.current !== callSessionId) {
                const was = { callSessionId: state.current, callLegId: state.legId };
                call.send({ rtc: "leave", callSessionId: was.callSessionId, callLegId: was.callLegId, id: call.nextId++ });
                call.hangUp("switched");
                call.request("leaveCall", was, "POST", true).catch(() => null);
            }
            if (through) call.keepPath(callSessionId, through, options.without);
            call.left.delete(callSessionId);
            delete call.asked[callSessionId];
            // the call on hold joined again (its lobby's Join): it is held no more
            if (state.held && state.held.callSessionId === callSessionId) state.held = null;
            // the presenter's call tab (plans/archive/Assist-Presenter.md §2.4): no camera or microphone, only its capture
            const publishOnly = !!options.publishOnly;
            if (publishOnly) call.presenterTab = true;
            const listenOnly = !publishOnly && !!options.listenOnly;
            const video = !publishOnly && !listenOnly && options.video !== false && !state.settings.cameraOff;
            state.current = callSessionId;
            state.legId = legId;
            // music and messages, in the user's other tabs too, are paused, and none plays until the call ends here
            if (moqui.sound && !call.sound) call.sound = moqui.sound.claim({ kind: "call" });
            // it had gone from here to another tab or device, and this page is in it again
            if (state.movedAway && state.movedAway.callSessionId === callSessionId) state.movedAway = null;
            if (state.calls[callSessionId]) call.stageFrame(state.calls[callSessionId]);
            const devices = root.navigator && root.navigator.mediaDevices;
            if (devices && devices.setCaptureHandleConfig && !call.captureHandle) {
                call.captureHandle = root.crypto.randomUUID();
                try { devices.setCaptureHandleConfig({handle:call.captureHandle,permittedOrigins:[root.location.origin]}); } catch (_) { /* optional */ }
            }
            state.phase = "joining";
            state.error = "";
            state.startedAt = state.startedAt || Date.now();
            const keep = publishOnly ? null : options.stream || state.localStream;
            state.listenOnly = listenOnly && !(keep && keep.getAudioTracks().length);
            state.audioOnly = listenOnly ? !(keep && keep.getVideoTracks().length) : !video;
            // the call may be over, or joined again, while the keys, the person's permission or the camera are waited for
            const attempt = (call.joinAttempt = (call.joinAttempt || 0) + 1);
            const over = () => state.current !== callSessionId || attempt !== call.joinAttempt;
            // given up while it is on its way: out of the call again
            const stop = () => { if (!over() && state.legId === legId) call.leave(); };
            if (options.signal) options.signal.addEventListener("abort", stop, { once: true });
            return call.prepareKeys(callSessionId, legId).then(() => {
                if (over()) return call.stopStream(keep);
                const media = keep ? Promise.resolve(keep) : publishOnly || listenOnly ? Promise.resolve(null) : call.getMedia(video);
                return media.then((stream) => {
                    if (over()) return call.stopStream(stream);
                    if (!stream && !publishOnly && !listenOnly) state.error = t("No microphone or camera: you can hear and see the others, they cannot hear or see you.");
                    state.localStream = stream;
                    // with push-to-talk the microphone starts off and the call unmuted: the others hear it while it is held
                    if (stream && ((state.settings.joinMuted && !listenOnly) || options.muted || state.muted || call.pushToTalk())) stream.getAudioTracks().forEach((track) => (track.enabled = false));
                    state.muted = state.listenOnly || !!(stream && !call.pushToTalk() && stream.getAudioTracks().some((track) => !track.enabled));
                    call.watchSpeech();
                    return call.connect(stream).then((done) => {
                        if (state.current === callSessionId && !publishOnly) {
                            // the mobile app's native call, with its name for a car or a watch; then its kind (the default
                            // audio route), after it, and its audio routes
                            call.tellJoined(callSessionId, call.hasVideo() && !state.cameraOff ? "video" : "voice")
                                .then(() => { call.toldStatus = null; call.hostStatus(); });
                            const host = root.moquiDesktop;
                            if (host && typeof host.callAudio === "function") Promise.resolve(host.callAudio()).then(call.setHostAudio, () => null);
                            call.listDevices();
                            call.offerAutoPip();
                        }
                        return done;
                    });
                });
            }, (err) => {
                // W8: this browser cannot take part in the encrypted call: no media at all, never plain media
                if (keep) keep.getTracks().forEach((track) => track.stop());
                call.hangUp("refused");
                call.e2eeRefused(callSessionId, err);
            }).catch((err) => {
                state.error = String((err && err.message) || err);
                state.phase = "idle";
                call.hostCallState(callSessionId, "left");
            }).finally(() => { if (options.signal) options.signal.removeEventListener("abort", stop); });
        },
        // W8: an encrypted call's keys before its media: this browser's device, named on the leg when it is not yet, and the
        // key protocol started with the call's roster; nothing for another call
        prepareKeys(callSessionId, legId) {
            // a guest's call is never encrypted (the server takes no guest in one); a call whose state cannot be read is not
            // joined, as it might be an encrypted one this page would otherwise send plain media to
            if (call.guest) return Promise.resolve(null);
            const known = state.calls[callSessionId];
            const viewOf = known ? Promise.resolve(known) : call.request("callState", { callSessionId }, "GET", true)
                .then((json) => json.call || null, () => { throw { reasonCode: "failed", message: t("The call could not be read: try again") }; });
            return viewOf.then((view) => {
                if (!view || !view.e2ee) {
                    if (moqui.callKeys && moqui.callKeys.state.active) moqui.callKeys.end();
                    return null;
                }
                if (!moqui.callKeys) throw { reasonCode: "unsupportedClient" };
                return moqui.callKeys.prepare().then((device) => {
                    const mine = (view.participants || []).flatMap((p) => p.legs || []).find((leg) => leg.callLegId === legId);
                    const named = mine && mine.deviceId === device.cryptoDeviceId ? Promise.resolve({ call: view })
                        : call.request("registerCallDevice", Object.assign({ callSessionId, callLegId: legId }, device), "POST", true);
                    return named.then((json) => {
                        if (json.reasonCode) throw { reasonCode: json.reasonCode, message: json.errors };
                        if (state.current !== callSessionId) return null;
                        state.e2eeNotice = null;
                        moqui.callKeys.begin(callSessionId, legId);
                        moqui.callKeys.onView(state.calls[callSessionId] || json.call);
                        return null;
                    });
                });
            });
        },

        // the ICE servers of this page's leg (the embedded TURN, or coturn), with a short-lived credential; none is no TURN
        fetchIceServers(callSessionId) {
            const asked = call.guest && call.guest.iceServers ? call.guest.iceServers()
                : call.request("iceServers", { callSessionId, callLegId: state.legId }, "GET");
            return Promise.resolve(asked).then((json) => (json && Array.isArray(json.iceServers) ? json.iceServers : []), () => []);
        },
        connect(stream) {
            // the latest connect wins: one that overlapped an earlier (a rejoin while a join was going) makes the only pc
            const attempt = (call.connectAttempt = (call.connectAttempt || 0) + 1);
            return call.fetchIceServers(state.current).then((iceServers) => {
                if (attempt !== call.connectAttempt) return null;
                // with what was turned on while the servers were asked for
                const now = state.localStream || stream;
                return call.useDirect(state.current) ? call.connectDirect(now, iceServers) : call.connectWith(now, iceServers);
            });
        },
        connectWith(stream, iceServers) {
            const id = state.current;
            const legId = state.legId;
            if (!id) return Promise.resolve();
            // W8: an end-to-end encrypted call's media only through its keys: without them (a call this page moved to, keys
            // ended) no media at all, never plain
            const known = state.calls[id];
            if (known && known.e2ee && !call.keysOn(id)) {
                if (call.pc) {
                    try { call.pc.close(); } catch (e) { /* closed */ }
                    call.pc = null;
                }
                state.phase = "idle";
                return Promise.reject(new Error(t("This call is end-to-end encrypted, and this page has no keys for it: join it again")));
            }
            if (call.unsubscribe) call.unsubscribe();
            const client = call.vm && call.vm.notificationClient;
            if (call.guest) call.unsubscribe = null;
            else if (client) call.unsubscribe = client.registerListener("rtc:" + id, call.onFrame);
            if (call.pc) {
                try { call.pc.close(); } catch (e) { /* closed */ }
            }
            const pc = new root.RTCPeerConnection({ bundlePolicy: "max-bundle", iceServers: iceServers || [] });
            call.pc = pc;
            call.chain = Promise.resolve();
            call.sentLayers = {};
            ++call.captureEpoch;
            // the presenter's call tab keeps its capture of the content tab through a rejoin: it is its only media
            const presenting = call.presenterTab && call.screenStream;
            if (!presenting) {
                if (call.screenStream) call.screenStream.getTracks().forEach(track => track.stop());
                call.screenStream = call.captureController = null;
                state.capture = null;
                state.sharing = false;
            }
            call.screenTx = call.screenAudioTx = null;
            call.pendingOffer = true;
            call.endDirect();
            state.path = "relay";
            const audio = stream && stream.getAudioTracks()[0];
            const camera = stream && stream.getVideoTracks()[0];
            const audioTx = audio ? pc.addTransceiver(audio, { direction: "sendonly", streams: [stream] }) : null;
            const videoTx = camera ? pc.addTransceiver(camera, { direction: "sendonly", streams: [stream], sendEncodings: LAYERS }) : null;
            // the camera's transceiver: video turned on later (addVideo) uses it again
            call.cameraTx = videoTx;
            if (presenting) {
                const screen = call.screenStream.getVideoTracks()[0], screenAudio = call.screenStream.getAudioTracks()[0];
                if (screen) call.screenTx = pc.addTransceiver(screen, { direction: "sendonly", streams: [call.screenStream] });
                if (screenAudio) call.screenAudioTx = pc.addTransceiver(screenAudio, { direction: "sendonly", streams: [call.screenStream] });
            }
            // with no microphone and no camera an offer has nothing in it, which no browser takes (max-bundle): one empty
            // audio line, so the page hears and sees the others
            // an encrypted call's without RED too: the media server goes by the first offer for every audio line after it
            const emptyTx = pc.getTransceivers().length ? null : pc.addTransceiver("audio", { direction: "inactive" });
            call.audioCodecs(audioTx || emptyTx, id);
            // W8: what an encrypted call's page sends goes through its SFrame worker
            if (call.keysOn(id)) {
                if (audioTx) moqui.callKeys.attachSender(audioTx.sender, "audio");
                if (videoTx) moqui.callKeys.attachSender(videoTx.sender, "video");
            }
            pc.ontrack = (event) => call.onTrack(event);
            // a candidate before the join is bound waits for it (the socket refuses a frame of a leg it has not joined)
            call.early = [];
            pc.onicecandidate = (event) => {
                if (!event.candidate || !event.candidate.candidate) return;
                const frame = { rtc: "candidate", callSessionId: id, callLegId: legId, candidate: event.candidate.candidate };
                if (call.early) call.early.push(frame);
                else call.send(frame);
            };
            // a lost path is first restarted (ICE restart), and joined again only when that does not bring it back
            pc.onconnectionstatechange = () => call.onConnectionState(pc);
            call.watch(pc);
            return pc.createOffer().then((offer) => pc.setLocalDescription(offer)).then(() => {
                call.publish = [audioTx, videoTx].filter((tx) => tx && tx.mid).map((tx) => ({ mid: tx.mid, source: tx === videoTx ? "camera" : "microphone" }))
                    .concat([[call.screenTx, "screen"], [call.screenAudioTx, "screenAudio"]].filter(([tx]) => presenting && tx && tx.mid)
                        .map(([tx, source]) => ({ mid: tx.mid, source })));
                if (pc !== call.pc) return;
                // the join's id: its "joined" (which carries it) is applied to this pc only, not to a later one's
                call.joinId = call.nextId++;
                call.send(Object.assign({ rtc: "join", callSessionId: id, callLegId: legId, sdp: pc.localDescription.sdp, id: call.joinId },
                    state.held ? { keep: [state.held.legId] } : {}));
            });
        },

        keysOn(callSessionId) {
            return !!(moqui.callKeys && moqui.callKeys.state.active && moqui.callKeys.state.callSessionId === callSessionId);
        },
        rejoin() {
            // one join at a time; "reconnecting" also shows an ICE restart, which may end in a join
            if (!state.current || call.rejoining) return;
            call.rejoining = true;
            state.phase = "reconnecting";
            setTimeout(() => {
                call.rejoining = false;
                if (!state.current) return;
                call.connect(state.localStream).catch((err) => (state.error = String((err && err.message) || err)));
            }, 500);
        },

        // The socket's frames for the call, one at a time in their order: a description is applied before the next
        // frame is looked at, so the SFU's offer that follows "joined" meets the page's own offer answered.
        onFrame(message) {
            const frame = message && message.rtc ? message : null;
            if (!frame || frame.callSessionId !== state.current) return;
            // the frames of this page's screen legs (the mobile app's share, which this socket signals for) go to the
            // app, those of one that ended nowhere: never to the page's own connection. A frame to another leg names it in
            // `to`; one without is the named leg's own (joined, offer, answer, error, ended).
            if (!frame.to && frame.callLegId && frame.callLegId !== state.legId && (call.screenLegIds || []).includes(frame.callLegId)) {
                call.chain = (call.chain || Promise.resolve())
                    .then(() => call.nativeFrame(frame))
                    .catch((err) => console.warn("screen frame " + frame.rtc + " failed", err));
                return;
            }
            call.chain = (call.chain || Promise.resolve())
                .then(() => call.handleFrame(frame))
                .catch((err) => console.warn("call frame " + frame.rtc + " failed", err));
        },
        handleFrame(frame) {
            const pc = call.pc;
            if (!pc || frame.callSessionId !== state.current) return null;
            switch (frame.rtc) {
                case "follow":
                    call.followFrame(frame);
                    break;
                case "ink":
                    call.inkFrame(frame);
                    break;
                case "ack":
                case "stage":
                    call.stageFrame(frame);
                    break;
                case "peer":
                    return call.onPeer(frame);
                case "joined":
                    // the answer to an earlier join of this page (its pc is closed): not this pc's
                    if (frame.id != null && call.joinId != null && frame.id !== call.joinId) return null;
                    call.generation = frame.generation;
                    call.stageFrame(frame);
                    // one who joined with the microphone off says so: nobody is told otherwise
                    if (state.muted) call.sendMute();
                    if (frame.direct) return call.onDirectJoined(frame);
                    return pc.setRemoteDescription({ type: "answer", sdp: call.withDtx(frame.sdp) }).then(() => {
                        call.pendingOffer = false;
                        (call.early || []).forEach((early) => call.send(early));
                        call.early = null;
                        if (call.afterRelayNative === state.current) {
                            call.afterRelayNative = null;
                            setTimeout(() => call.shareNative(), 0);
                        }
                        if (call.afterRelayStage?.callSessionId === state.current) {
                            const {previous:prev,kind,wikiPageId} = call.afterRelayStage;
                            call.afterRelayStage = null;
                            call.stageCommand(prev && state.shareMode !== "CsmAsk" ? "take" : "ask", {previousLegId:prev || undefined,kind,wikiPageId});
                        }
                        (call.publish || []).forEach((p) =>
                            call.send({ rtc: "publish", callSessionId: state.current, callLegId: state.legId, mid: p.mid, source: p.source }));
                    }, (err) => (state.error = String(err)));
                case "answer":
                    return pc.setRemoteDescription({ type: "answer", sdp: call.withDtx(frame.sdp) }).then(() => (call.pendingOffer = false), () => null);
                case "offer":
                    // impolite: while this page's own offer is out, the SFU's waits; the SFU gives way and offers again
                    if (call.pendingOffer || pc.signalingState !== "stable") return null;
                    // DTX again: the browser takes its Opus parameters from the latest description of the other side
                    return pc.setRemoteDescription({ type: "offer", sdp: call.withDtx(frame.sdp) })
                        .then(() => pc.getTransceivers().forEach((tx) => call.audioCodecs(tx, state.current)))
                        .then(() => pc.createAnswer())
                        .then((answer) => pc.setLocalDescription(answer))
                        .then(() => call.send({ rtc: "answer", callSessionId: state.current, callLegId: state.legId, offerId: frame.offerId, sdp: pc.localDescription.sdp }));
                case "connected":
                    state.phase = "connected";
                    break;
                case "mediaLost":
                    call.rejoin();
                    break;
                case "track":
                    if (frame.callLegId === state.legId) break;
                    call.trackSources[frame.callLegId + ":" + frame.mid] = frame.source;
                    if (!frame.open) call.dropTrack(frame.callLegId, frame.mid);
                    else call.sortTracks(frame.callLegId);
                    break;
                case "activeSpeaker":
                    state.speaker = frame.speaker || null;
                    call.chooseLayers();
                    call.hostStatus();
                    break;
                case "layer":
                    if (frame.publisher) call.remote(frame.publisher).audioOnly = frame.layer == null;
                    break;
                case "reaction":
                    if (frame.from) call.react(frame.from, frame.emoji);
                    break;
                case "participant":
                    if (frame.from || frame.callLegId === state.legId) break;
                    call.remote(frame.callLegId).connected = !!frame.connected;
                    if (!frame.connected) delete state.remotes[frame.callLegId];
                    break;
                case "mute":
                    if (frame.from && frame.from !== state.legId) {
                        Object.assign(call.remote(frame.from), { muted: !!frame.audioMuted, cameraOff: !!frame.cameraOff });
                        call.noteVideo(frame.from);
                    }
                    break;
                case "hand":
                    // the media server numbers the hands as they go up (handOrder), this page's own too, whose frame names
                    // nobody; an answer to a press before the last one says nothing of the hand as it is now
                    const order = (frame.raised && Number(frame.handOrder)) || 0;
                    if (frame.from && frame.from !== state.legId) Object.assign(call.remote(frame.from), { hand: !!frame.raised, handOrder: order });
                    else if (!!frame.raised === state.hand) state.handOrder = order;
                    break;
                case "quality":
                    state.quality = frame.kbps;
                    break;
                case "agent":
                    call.agentFrame(frame);
                    break;
                case "presenter":
                    call.presenterFrame(frame);
                    break;
                case "assistLook":
                    call.lookFrame(frame);
                    break;
                case "assistWatch":
                    call.watchFrame(frame);
                    break;
                case "caption":
                case "captions":
                    call.onCaption(frame);
                    // the media server makes captions and recordings: a direct call moves there for them
                    if (frame.rtc === "captions" && frame.state === "on") call.toRelay("captions");
                    break;
                case "recording":
                    call.recordingFrame(frame);
                    if (frame.state === "recording" || frame.state === "paused") call.toRelay("recording");
                    break;
                case "ended":
                    call.hangUp(frame.reason || "ended");
                    break;
                case "error":
                    // a refused follow frame (a pointer move too many, the stage just changed) needs nothing of the person
                    if (frame.code === "staleGeneration" || frame.follow) return null;
                    // the server keeps this call on the media server (a third person, Always relay): there it goes
                    if (frame.code === "notDirect" && call.direct) return call.toRelay("refused");
                    state.error = t(frame.message || frame.code);
                    if (frame.code === "notFound" || frame.code === "callEnded" || frame.code === "legClosed") call.hangUp("ended");
                    break;
                default:
                    break;
            }
            return null;
        },

        remote(legId) {
            if (!state.remotes[legId]) {
                state.remotes[legId] = { legId, name: call.nameOf(legId), stream: null, screen: null, connected: true, muted: false,
                    cameraOff: false, hand: false, handOrder: 0, reaction: null, audioOnly: false, videoShown: null, firstSeen: 0 };
                call.tracks[legId] = [];
            }
            return state.remotes[legId];
        },
        // A leg's tracks as two streams: its camera and microphone, and its screen share (by the SFU's track frames)
        sortTracks(legId) {
            const remote = state.remotes[legId];
            const tracks = (call.tracks[legId] || []).filter((tr) => tr.readyState !== "ended");
            if (!remote) return;
            const isScreen = (tr) => {
                const source = call.trackSources[call.trackKey(legId,tr.id)];
                return source === "screen" || source === "screenAudio";
            };
            const main = tracks.filter((tr) => !isScreen(tr));
            const screen = tracks.filter(isScreen);
            remote.stream = main.length ? new root.MediaStream(main) : null;
            remote.screen = screen.some((tr) => tr.kind === "video") ? new root.MediaStream(screen) : null;
            call.chooseLayers();
            call.noteVideo(legId);
        },
        react(legId, emoji) {
            const remote = call.remote(legId);
            remote.reaction = String(emoji || "").slice(0, 8);
            setTimeout(() => { if (remote.reaction === emoji) remote.reaction = null; }, 3000);
        },
        // the person of a leg and the leg itself, of a screen share that of the page which shares
        legAndPerson(legId) {
            const view = state.calls[state.current];
            for (const person of (view && view.participants) || []) {
                const leg = (person.legs || []).find((one) => one.callLegId === legId);
                if (leg) return { person, leg: (leg.screenOfLegId && person.legs.find((one) => one.callLegId === leg.screenOfLegId)) || leg };
            }
            return {};
        },
        // who a leg is: with the tab where somebody is in the call with two ("John Doe · a3f2"), and the user's own others
        nameOf(legId) {
            const { person, leg } = call.legAndPerson(legId);
            if (!person) return t("Someone");
            if (call.isOwnLeg(legId)) return leg.tab ? t("Your tab {tab}").replace("{tab}", leg.tab) : t("Your other tab");
            return leg.tab ? person.displayName + " · " + leg.tab : person.displayName;
        },
        // whether a leg is the user's own in another tab, or on another device
        isOwnLeg(legId) {
            const { person, leg } = call.legAndPerson(legId);
            return !!person && !!call.me && person.userId === call.me && leg.callLegId !== state.legId;
        },
        onTrack(event) {
            const stream = event.streams && event.streams[0];
            const legId = stream ? stream.id : "";
            if (!legId || legId === state.legId) return;
            // W8: what an encrypted call's page receives is decrypted with the keys of the leg it comes from
            if (call.keysOn(state.current) && event.receiver) moqui.callKeys.attachReceiver(event.receiver, event.track.kind, legId);
            call.remote(legId);
            const list = call.tracks[legId];
            if (!list.includes(event.track)) list.push(event.track);
            event.track.onended = () => call.dropTrack(legId, null, event.track);
            call.sortTracks(legId);
        },
        // str0m removes ":" from its SDP msid tokens. Resolve the browser track id within
        // its leg, which also distinguishes e.g. leg 10 mid 02 from leg 100 mid 2.
        trackKey(legId, id) {
            return id.startsWith(legId) && !id.startsWith(legId + ":") ? legId + ":" + id.slice(legId.length) : id;
        },
        dropTrack(legId, mid, track) {
            const list = call.tracks[legId];
            if (!list) return;
            call.tracks[legId] = list.filter((tr) => (track ? tr !== track : call.trackKey(legId,tr.id) !== legId + ":" + mid));
            call.sortTracks(legId);
        },

        // ---- what to receive: each publisher's layer by how big it is shown ----
        // In the speaker view the speaker (or a screen share) is large and the rest small; in the grid the tiles shrink with
        // their number; off the call's screen (the LiveCall window) only the speaker is shown.
        // A page that shows people in its own way says what it shows by a wish (below); without one this is all there is.
        chooseLayers() {
            const legs = Object.keys(state.remotes);
            // the direct path has no layers to choose: the other page sends one
            if (!state.current || !legs.length || call.direct) return;
            const sharing = (call.shareKind(state.stage.kind) || (state.stage.kind==="follow" && call.guest)) && state.stage.callLegId;
            const main = sharing || state.speaker || legs[0];
            const wishes = Array.from(call.wishes).filter((wish) => wish.legs);
            const layers = {};
            for (const leg of legs) {
                if (sharing && state.network?.level === "poor") layers[leg] = leg === sharing ? "high" : "none";
                else if (state.layout === "speaker" || call.offScreen) layers[leg] = leg === main ? (call.offScreen ? "mid" : "high") : call.offScreen ? "none" : "low";
                else layers[leg] = legs.length <= 2 ? "high" : legs.length <= 4 ? "mid" : "low";
                if (!wishes.length) continue;
                // the call's own window put away shows nobody
                if (call.windowAway) layers[leg] = "none";
                for (const wish of wishes) {
                    const wanted = call.wishedLayer(wish.legs[leg]);
                    if (LAYER_RANK.indexOf(wanted) > LAYER_RANK.indexOf(layers[leg])) layers[leg] = wanted;
                }
            }
            // on a poor network a share that is shown has it all: no camera is received beside it, whoever wishes for one
            const shareShown = sharing && (!call.windowAway || wishes.some((wish) => wish.legs[sharing] && wish.legs[sharing].screen));
            if (wishes.length && shareShown && state.network?.level === "poor") legs.forEach((leg) => { if (leg !== sharing) layers[leg] = "none"; });
            call.sentLayers = call.sentLayers || {};
            const now = Date.now();
            let later = 0;
            for (const leg of legs) {
                if (call.sentLayers[leg] === layers[leg]) { delete call.lowerAt[leg]; continue; }
                // with a wish, less is asked for only when it stays less: a glance away and back costs no keyframe
                if (wishes.length && LAYER_RANK.indexOf(layers[leg]) < LAYER_RANK.indexOf(call.sentLayers[leg])) {
                    const at = call.lowerAt[leg] || (call.lowerAt[leg] = now + call.LOWER_WAIT_MS);
                    if (at > now) { later = later ? Math.min(later, at - now) : at - now; continue; }
                }
                delete call.lowerAt[leg];
                call.sentLayers[leg] = layers[leg];
                call.send({ rtc: "subscribe", callSessionId: state.current, callLegId: state.legId, publisher: leg, layer: layers[leg] });
            }
            clearTimeout(call.lowerTimer);
            if (later) call.lowerTimer = setTimeout(() => call.chooseLayers(), later + 5);
        },
        // What a part of the page shows of the people in the call: call.wish(name), then set({[legId]: {camera: "none",
        // "low", "medium" or "high", screen: true or false}}) as that changes (all it shows, each time), and end(). What is
        // received of each person is the greatest that any part wishes for, the call's own window among them while it is
        // open; but while a share is shown on a poor network, that share alone. The media server takes one layer a person: a
        // camera and a screen of one leg come together.
        wishes: new Set(),
        lowerAt: {},
        lowerTimer: null,
        LOWER_WAIT_MS: 1500,
        wish(name) {
            const wish = { name: name || "", legs: null };
            call.wishes.add(wish);
            return {
                set(legs) {
                    if (!call.wishes.has(wish)) return;
                    wish.legs = Object.assign({}, legs);
                    call.chooseLayers();
                },
                end() {
                    if (call.wishes.delete(wish)) call.chooseLayers();
                }
            };
        },
        wishedLayer(wished) {
            if (!wished) return "none";
            if (wished.screen) return "high";
            return { low: "low", medium: "mid", high: "high" }[wished.camera] || "none";
        },
        // The call's own window minimized, folded or put away: it shows nobody. The dock says so of what it does, and a page that
        // covers the window in a name of its own (by): it is away for as long as either says so
        awayBy: new Set(),
        setWindowAway(away, by = "dock") {
            if (away) call.awayBy.add(by);
            else call.awayBy.delete(by);
            if (call.windowAway === call.awayBy.size > 0) return;
            call.windowAway = call.awayBy.size > 0;
            call.chooseLayers();
        },

        // ---- how loud each person is heard ----
        // setVolume(legId, 0 to 1): of all audio of that person, for the call's length. It holds for the leg it was set for,
        // and once that is gone for the person's others (they moved to another device, or joined again); while two of theirs
        // are there each has its own. The user's own other tabs are not heard until they are turned up, each for itself: only one
        // that moved to another device is heard there too. It is the audio element's volume, or, where a page cannot set that
        // (an iPhone), a gain between the stream and the speakers.
        legsBefore(legId) {
            const { person, leg: mine } = call.legAndPerson(legId);
            if (!person) return [];
            if (call.isOwnLeg(legId)) {
                const moved = [];
                for (let leg = mine; leg && leg.movedFromLegId && !moved.includes(leg.movedFromLegId); leg = person.legs.find((one) => one.callLegId === leg.movedFromLegId)) {
                    moved.push(leg.movedFromLegId);
                }
                return moved;
            }
            const gone = (leg) => leg.status !== "answered" || leg.callLegId === mine.movedFromLegId;
            return person.legs.filter((leg) => leg.callLegId !== legId && gone(leg)).map((leg) => leg.callLegId).reverse();
        },
        setVolume(legId, volume) {
            const wanted = Number(volume);
            if (!legId || !state.current || !Number.isFinite(wanted)) return;
            const value = Math.round(Math.max(0, Math.min(1, wanted)) * 100) / 100;
            if (call.volumeOf(legId) === value) return;
            if (!state.volumes[state.current]) state.volumes[state.current] = {};
            const volumes = state.volumes[state.current];
            call.legsBefore(legId).forEach((id) => { delete volumes[id]; });
            volumes[legId] = value;
        },
        volumeOf(legId) {
            const volumes = state.volumes[state.current] || {};
            const set = [legId].concat(call.legsBefore(legId)).find((id) => id in volumes);
            return set ? volumes[set] : call.isOwnLeg(legId) ? 0 : 1;
        },
        legOfStream(stream) {
            const remote = stream && Object.values(state.remotes).find((r) => r.stream === stream || r.screen === stream);
            return remote ? remote.legId : null;
        },
        // whether this browser takes the volume of a media element from the page: an iPhone keeps it at 1
        setsVolume() {
            if (call.volumeTaken == null) {
                const el = root.document.createElement("audio");
                el.volume = 0.5;
                call.volumeTaken = el.volume === 0.5;
            }
            return call.volumeTaken;
        },
        volumeTaken: null,
        mixer: null,
        gains: new WeakMap(),
        dropGain(el) {
            const had = call.gains.get(el);
            if (!had) return;
            had.source.disconnect();
            had.gain.disconnect();
            call.gains.delete(el);
        },
        hear(el, stream, volume) {
            if (call.setsVolume()) { el.volume = volume; return; }
            const had = call.gains.get(el);
            // in full or not at all needs no gain, and the browser's echo canceller knows what an element plays
            const between = !!stream && volume > 0 && volume < 1 && stream.getAudioTracks().length > 0;
            if (had && (!between || had.stream !== stream || had.ctx !== call.mixer)) call.dropGain(el);
            const ctx = between ? call.mix() : null;
            if (!ctx) { el.muted = volume === 0; return; }
            let node = call.gains.get(el);
            if (!node) {
                node = { stream, ctx, source: ctx.createMediaStreamSource(stream), gain: ctx.createGain() };
                node.gain.gain.value = volume;
                node.source.connect(node.gain).connect(ctx.destination);
                call.gains.set(el, node);
            } else node.gain.gain.setTargetAtTime(volume, ctx.currentTime, 0.05);
            // the element goes on playing, unheard; until the page may sound by itself (a first click) it is heard as it is
            el.muted = ctx.state === "running";
            if (!el.muted) ctx.addEventListener("statechange", () => { if (call.gains.get(el) === node) el.muted = ctx.state === "running"; }, { once: true });
        },
        mix() {
            const Ctx = root.AudioContext || root.webkitAudioContext;
            if (call.mixer || !Ctx) return call.mixer;
            const ctx = (call.mixer = new Ctx());
            const wake = () => { if (ctx.state === "suspended") Promise.resolve(ctx.resume()).catch(() => null); };
            wake();
            ["pointerdown", "keydown"].forEach((type) => root.addEventListener(type, wake, { capture: true, once: true }));
            return ctx;
        },

        // ---- the calls of chat rooms: whether one is going on, and how many are in it ----
        // watchRooms(ids, {through}): state.roomCalls has the rooms whose call the user may join, asked for now and kept by the
        // pushes, until the function it answers is called; a room that is not there is one they may not join, or none.
        // by room: {paths: the transitions it is watched through, each {count, found: whether its last answer had it}, pushed}
        roomWatches: new Map(),
        roomAsks: new Map(),
        roomPushes: 0,
        watchRooms(ids, options) {
            const path = call.pathOf(options && options.through);
            const rooms = Array.from(new Set((ids || []).map((id) => String(id || "")).filter((id) => id)));
            const fresh = [];
            for (const id of rooms) {
                if (!call.roomWatches.has(id)) call.roomWatches.set(id, { paths: new Map(), pushed: 0 });
                const paths = call.roomWatches.get(id).paths;
                // the first through these transitions: they may tell of a room that others do not
                if (!paths.has(path)) {
                    paths.set(path, { count: 0, found: false });
                    fresh.push(id);
                }
                paths.get(path).count += 1;
            }
            call.askRooms(fresh, path);
            let ended = false;
            return () => {
                if (ended) return;
                ended = true;
                for (const id of rooms) {
                    const watch = call.roomWatches.get(id), by = watch && watch.paths.get(path);
                    if (!by || --by.count > 0) continue;
                    watch.paths.delete(path);
                    if (watch.paths.size) continue;
                    call.roomWatches.delete(id);
                    delete state.roomCalls[id];
                }
            };
        },
        // the rooms asked for in one moment go in one request for each path (only: that one; else each a room is watched
        // through), at most 100 in each
        askRooms(ids, only) {
            for (const id of ids) {
                const watch = call.roomWatches.get(id);
                for (const path of only !== undefined ? [only] : watch ? watch.paths.keys() : []) {
                    if (!call.roomAsks.has(path)) call.roomAsks.set(path, new Set());
                    call.roomAsks.get(path).add(id);
                }
            }
            if (call.roomTimer || !call.roomAsks.size) return;
            call.roomTimer = setTimeout(() => {
                call.roomTimer = null;
                const asks = Array.from(call.roomAsks);
                call.roomAsks.clear();
                for (const [path, asked] of asks) {
                    const list = Array.from(asked).filter((id) => call.roomWatches.has(id) && call.roomWatches.get(id).paths.has(path));
                    for (let at = 0; at < list.length; at += 100) call.askRoomsNow(list.slice(at, at + 100), path);
                }
            }, 0);
        },
        askRoomsNow(ids, path) {
            const asked = call.roomPushes;
            return call.request("roomCalls", { chatRoomIdList: ids.join(",") }, "GET", true, path).then((json) => {
                if (json.errors) return;
                const found = new Map((json.roomCallList || []).map((room) => [room.chatRoomId, room]));
                for (const id of ids) {
                    const watch = call.roomWatches.get(id), by = watch && watch.paths.get(path);
                    if (!by) continue;
                    by.found = found.has(id);
                    // what was pushed after this was asked is newer
                    if (watch.pushed > asked) continue;
                    if (by.found) call.noteRoomCall(found.get(id));
                    else if (!Array.from(watch.paths.values()).some((other) => other.found)) delete state.roomCalls[id];
                }
            }, () => null);
        },
        roomCallPush(room) {
            const watch = call.roomWatches.get(room.chatRoomId);
            if (!watch) return;
            watch.pushed = call.roomPushes += 1;
            call.noteRoomCall(room);
        },
        noteRoomCall(room) {
            state.roomCalls[room.chatRoomId] = { callSessionId: room.callSessionId || null, inCount: (room.callSessionId && Number(room.inCount)) || 0 };
        },
        setOffScreen(off) {
            if (call.offScreen === off) return;
            call.offScreen = off;
            call.chooseLayers();
        },
        setLayout(layout) {
            state.layout = layout === "speaker" ? "speaker" : "grid";
            call.chooseLayers();
        },

        // ---- screen share: a track of its own, offered by the page; the SFU answers ----
        // The engine grants a leg the stage before it can publish. The browser's picker is
        // opened by a second user gesture after the grant, including an asynchronous host approval.
        // ---- the Assist presenter (plans/archive/Assist-Presenter.md §2.4, §2.6, §2.10) ----
        // A share's kinds: a person's screen, and the presenter's browser.
        shareKind(kind) { return kind === "screen" || kind === "browser"; },
        presenterFrame(frame) {
            state.presenter = frame.state === "ended" ? null : Object.assign({}, frame);
            if (!state.presenter) state.presenterPage = null;
        },
        isBrowserLeg(legId) {
            const view = state.calls[state.current];
            return !!legId && !!view && (view.participants || []).some((p) => (p.legs || []).some((leg) => leg.callLegId === legId && leg.type === "browser"));
        },
        // a presenter service of the current call's presenter (the transitions of BasicComms Calls.xml)
        presenterRequest(name, params) {
            return call.request(name, Object.assign({ callSessionId: state.current,
                presenterSessionId: state.presenter ? state.presenter.presenterSessionId : null }, params || {}));
        },
        // Open in my view: the screen the presenter's browser shows, in this member's own shell under their own account
        openPresenterPage() {
            const target = state.presenterPage;
            if (!target || !call.vm || call.guest) return;
            const query = new URLSearchParams(target.params || {}).toString();
            if (call.wide()) state.panel = state.current;
            call.vm.setUrl(target.path + (query ? "?" + query : ""));
        },
        // The call tab's capture of the content tab: the worker's Chromium picks the tab by its title, with no picker
        // (--auto-select-tab-capture-source-by-title), and the capture is this leg's screen from its first packet; the
        // server puts it on the stage (kind browser) once this resolves.
        async presenterCapture(callSessionId, legId, withAudio) {
            const media = root.navigator && root.navigator.mediaDevices;
            if (!media || !media.getDisplayMedia) throw new Error("no getDisplayMedia");
            const stream = await media.getDisplayMedia({ video: { frameRate: 30, width: { max: 3840 }, height: { max: 3840 } },
                audio: !!withAudio, preferCurrentTab: false, selfBrowserSurface: "exclude" });
            const video = stream.getVideoTracks()[0];
            if (!video) throw new Error("the capture has no video");
            video.contentHint = "detail";
            // the content tab closed or crashed: nothing more to send; the page says so to the worker
            video.onended = () => {
                state.sharing = false;
                if (root.presenterCall) Object.assign(root.presenterCall, { state: "failed", error: "the capture ended" });
            };
            call.presenterTab = true;
            call.screenStream = stream;
            state.capture = { surface: "tab", crop: "", audio: !!stream.getAudioTracks().length, ownTab: false };
            state.sharing = true;
            await call.join(callSessionId, legId, { publishOnly: true });
            const settings = (video.getSettings && video.getSettings()) || {};
            return { width: settings.width || null, height: settings.height || null };
        },
        // what the presenter's call tab reports to its worker
        presenterStatus() {
            return { phase: state.phase, sharing: state.sharing, error: state.error, current: state.current, legId: state.legId,
                onStage: state.stage.kind === "browser" && !!state.legId && state.stage.callLegId === state.legId };
        },
        // the content tab's internal screen, as a presenting page's follow navigate: to member pages only
        presenterFollow(path, params) {
            if (call.guest || !state.current || state.stage.kind !== "browser" || state.stage.callLegId !== state.legId) return false;
            const target = call.followPath(String(path || "") + "?" + new URLSearchParams(params || {}));
            if (!target) return false;
            call.send({ rtc: "follow", action: "navigate", callSessionId: state.current, callLegId: state.legId, path: target.path, params: target.params });
            return true;
        },
        stageCommand(action, options) {
            if (!call.pc || !state.current) return;
            call.send(Object.assign({rtc:"stage", action, kind:"screen", id:call.nextId++,
                callSessionId:state.current, callLegId:state.legId}, options));
        },
        // The screen and record parameters a presenter sends, by the server's rules (rtc/follow.rs): both are checked
        // against the same vectors (test/client/pages/follow-vectors.json).
        followPath(value) {
            try {
                const url=new URL(value,root.location.href);
                const app=url.pathname.replace(/^\/(qapps|apps)\//,"");
                if(url.origin!==root.location.origin || app===url.pathname || app.length>1024 ||
                    !app.split("/").every(s=>/^[A-Za-z0-9_-]{1,100}$/.test(s)) || moqui.isVaultPath?.(url.pathname))return null;
                const params={};
                for(const [name,value] of url.searchParams) {
                    if(Object.keys(params).length>=32)break;
                    if(/^[\w.:-]{1,100}$/.test(name) && (name==="id" || /(?:Id|Name)$/.test(name)) &&
                        (name==="callSessionId" || !/session/i.test(name)) &&
                        !/token|password|secret|credential|apikey|accesskey|privatekey|signingkey|authorization|csrf|cookie/i.test(name) &&
                        /^[\w.:-]{1,100}$/.test(value))params[name]=value;
                }
                return {path:url.pathname,params};
            } catch(_){return null;}
        },
        followSend(action,fields) {
            if(!call.guest && state.current && state.stage.kind==="follow")
                call.send({rtc:"follow",action,callSessionId:state.current,callLegId:state.legId,...fields});
        },
        followLocalNav() {
            if(state.stage.kind!=="follow")return;
            if(state.stage.callLegId===state.legId){
                call.followPointer=null;call.queueFollow(0);
            } else if(!call.applyingFollow)call.setFollowing(false);
        },
        followPage(){return root.document.querySelector("#m-canvas .q-page:not([style*='display: none'])");},
        visibleSection(page) {
            const header=root.document.querySelector(".q-layout .q-header"), top=Math.max(page.getBoundingClientRect().top,0,
                header?.getBoundingClientRect().bottom || 0);
            const selector="section[id],article[id],h1[id],h2[id],h3[id],[role=region][id],.m-box[id],.m-container-box[id]";
            let nearest=null,y=-Infinity;
            for(const el of page.querySelectorAll(selector)) {
                const edge=el.getBoundingClientRect().top;
                if(edge<=top+10 && edge>=y && el.getClientRects().length && /^[\w.:-]{1,100}$/.test(el.id)){
                    nearest=el.id;y=edge;
                }
            }
            return nearest;
        },
        queueFollow(delay=160) {
            if(call.followTimer && delay)return;
            clearTimeout(call.followTimer);call.followTimer=setTimeout(()=>{
                call.followTimer=null;
                if(state.stage.kind!=="follow" || state.stage.callLegId!==state.legId || call.guest)return;
                const target=call.followPath(root.location.href);
                if(!target)return;
                const page=call.followPage();
                if(page){
                    const section=call.visibleSection(page);
                    if(section)target.section=section;
                    const dialog=Object.entries(call.vm?.activeContainers || {}).find(([,c])=>c?.isShown && ["mContainerDialog","mDynamicDialog"].includes(c.$options?.name));
                    if(dialog)target.dialog=dialog[0];
                    if(call.followPointer)target.pointer=call.followPointer;
                }
                const wire=JSON.stringify(target), screen=JSON.stringify([target.path,target.params]);
                if(wire!==call.lastFollowSent){
                    // the same screen with only the pointer, section or dialog moved: the server needs not resolve it again
                    const action=screen===call.lastFollowScreen?"locate":"navigate";
                    call.lastFollowSent=wire;call.lastFollowScreen=screen;call.followSend(action,target);
                }
            },delay);
        },
        followStart(stage) {
            call.followReset();
            if(stage.kind!=="follow" || call.guest)return;
            if(stage.callLegId!==state.legId){
                state.following=true;
                // A shell screen can mount its data-driven sections after the route itself has loaded.
                const observer=new MutationObserver(()=>{
                    if(!state.following || state.followDenied || call.followPending || !call.followLatest?.section || call.followSection?.isConnected)return;
                    clearTimeout(call.followLocateTimer);call.followLocateTimer=setTimeout(()=>call.followLocate(),0);
                });
                observer.observe(root.document.querySelector("#m-canvas") || root.document.body,{childList:true,subtree:true});
                call.followCleanup=()=>observer.disconnect();
                call.followSend("catchUp");return;
            }
            const pointer=e=>{
                const el=e.target.closest?.("[id]");
                if(!el || !call.followPage()?.contains(el) || !/^[\w.:-]{1,100}$/.test(el.id))return;
                const r=el.getBoundingClientRect();
                if(!r.width || !r.height)return;
                const unit=n=>Math.max(0,Math.min(1,Math.round(n*1000)/1000));
                call.followPointer={id:el.id,x:unit((e.clientX-r.left)/r.width),y:unit((e.clientY-r.top)/r.height)};call.queueFollow();
            };
            const scroll=()=>call.queueFollow();
            root.document.addEventListener("pointermove",pointer,{passive:true});
            root.document.addEventListener("scroll",scroll,true);
            const dialogs=new MutationObserver(records=>{
                if(records.some(r=>[...r.addedNodes,...r.removedNodes].some(n=>n.nodeType===1 && (n.matches?.(".q-dialog,[role=dialog]") || n.querySelector?.(".q-dialog,[role=dialog]")))))call.queueFollow();
            });
            dialogs.observe(root.document.body,{childList:true,subtree:true});
            call.followCleanup=()=>{root.document.removeEventListener("pointermove",pointer);root.document.removeEventListener("scroll",scroll,true);dialogs.disconnect();};
            call.queueFollow(0);
        },
        followReset(){
            clearTimeout(call.followTimer);clearTimeout(call.followLocateTimer);call.followCleanup?.();call.followCleanup=null;
            call.followPointer=null;call.lastFollowSent=null;call.lastFollowScreen=null;call.followKey=null;call.followLatest=null;call.followPending=null;
            call.followMarker?.remove();call.followMarker=null;call.followSection=null;call.followOpenDialog=null;
            state.following=false;state.followDenied=false;call.followSequence=(call.followSequence || 0)+1;
        },
        setFollowing(on){
            state.following=on;state.followDenied=false;call.followSequence++;call.followPending=null;call.followKey=null;
            if(on)call.followSend("catchUp");
            else {call.followMarker?.remove();call.followMarker=null;clearTimeout(call.followLocateTimer);}
        },
        followLocate(retry=0){
            if(!state.following || state.followDenied || !call.followLatest)return;
            const f=call.followLatest, page=call.followPage(), named=id=>{const el=id && root.document.getElementById(id);return el && page?.contains(el)?el:null;};
            const section=named(f.section);
            if(section && call.followSection!==section){
                section.scrollIntoView({block:"start"});call.followSection=section;
            }else if(!f.section && call.followSection){
                page?.scrollIntoView({block:"start"});call.followSection=null;
            }
            const dialogs=call.vm?.activeContainers || {},dialog=f.dialog && dialogs[f.dialog];
            if(call.followOpenDialog && call.followOpenDialog!==f.dialog)dialogs[call.followOpenDialog]?.hide?.();
            if(dialog && ["mContainerDialog","mDynamicDialog"].includes(dialog.$options?.name)){dialog.isShown=true;call.followOpenDialog=f.dialog;}
            const el=named(f.pointer?.id);
            if(el){
                if(!call.followMarker){call.followMarker=root.document.createElement("i");call.followMarker.className="m-follow-pointer";
                    call.followMarker.setAttribute("aria-hidden","true");Object.assign(call.followMarker.style,{position:"fixed",zIndex:5000,pointerEvents:"none",
                        width:"12px",height:"12px",borderRadius:"50%",background:"#c62828",border:"2px solid white",boxShadow:"0 0 2px black",transform:"translate(-50%,-50%)"});
                    root.document.body.append(call.followMarker);}
                const r=el.getBoundingClientRect();Object.assign(call.followMarker.style,{left:r.left+r.width*f.pointer.x+"px",top:r.top+r.height*f.pointer.y+"px"});
            }else{call.followMarker?.remove();call.followMarker=null;}
            if(retry<12 && ((!section && f.section) || (!el && f.pointer) || (!dialog && f.dialog))){
                clearTimeout(call.followLocateTimer);call.followLocateTimer=setTimeout(()=>call.followLocate(retry+1),100);
            }
        },
        // A form on the follower's page with changes not saved, or a dialog it opened itself (not the presenter's,
        // which following opened): taking the follower to another screen would lose them.
        followBusy() {
            if((moqui.screenForms || []).some(form=>form?.hasFieldsChanged && form.$el?.isConnected !== false))return true;
            const containers=call.vm?.activeContainers || {};
            if(Object.entries(containers).some(([id,c])=>c?.isShown && id!==call.followOpenDialog))return true;
            const followShown=call.followOpenDialog && containers[call.followOpenDialog]?.isShown ? 1 : 0;
            return root.document.querySelectorAll(".q-dialog").length>followShown;
        },
        async followFrame(frame) {
            if(state.stage.kind==="browser"){
                // the presenter's browser on an internal screen: offered as Open in my view, never followed
                if(call.guest || frame.action!=="navigate" || frame.from!==state.stage.callLegId || frame.from===state.legId)return;
                const target=call.followPath(String(frame.path || "")+"?"+new URLSearchParams(frame.params || {}));
                state.presenterPage=target && target.path===frame.path ? target : null;
                return;
            }
            if(call.guest || (frame.followEpoch && frame.followEpoch!==state.stage.followEpoch) || frame.action!=="navigate" || state.stage.kind!=="follow" || frame.from!==state.stage.callLegId ||
                frame.from===state.legId || !state.following || !call.vm)return;
            const target=call.followPath(frame.path);
            if(!target || target.path!==frame.path)return;
            const filtered=call.followPath(target.path+"?"+new URLSearchParams(frame.params || {}));
            const query=new URLSearchParams(Object.entries(filtered.params).sort()).toString(), suffix=query?"?"+query:"", key=target.path+suffix;
            call.followLatest=frame;
            if(call.followKey===key){if(!state.followDenied)call.followLocate();return;}
            if(call.followPending===key)return;
            // the follower's own unsaved work or dialog stays: following pauses, and Follow again catches up
            if(call.followBusy())return call.setFollowing(false);
            const sequence=++call.followSequence;call.followPending=key;
            try {
                const path=target.path.replace(/^\/qapps\//,"/apps/");
                // A follower's own authenticated request must succeed before data or identifiers can enter the shell.
                const reads=[path+".qvt"+suffix];
                const app=call.appPaths().find(prefix=>path.startsWith(prefix+"/"));
                const screen=app && path.slice(app.length);
                const board=screen==="/Boards/Board" && filtered.params.wikiPageId;
                const room=screen==="/Chat" && filtered.params.chatRoomId;
                const meeting=screen==="/Calls/Call" && filtered.params.callSessionId;
                if(board)reads.push(path+"/board"+suffix);
                if(room)reads.push(path+"/room"+suffix);
                if(meeting)reads.push(app+"/Calls/callState"+suffix);
                const replies=await Promise.all(reads.map(url=>moqui.fetchHere(url,{credentials:"same-origin",
                    headers:{"X-Moqui-Client-Modes":"qvue,qjs","Accept":"text/html,application/json"}})));
                if(sequence!==call.followSequence || !state.following)return;
                if(replies.some(r=>!r.ok || r.status===205 || r.headers.has("X-Redirect-To")))throw new Error();
                const record=replies[1] && await replies[1].json();
                if(sequence!==call.followSequence || !state.following)return;
                if(record?.errors || (meeting && !record?.call) || (room && (!record?.room || record?.access?.canRead===false)))throw new Error();
                if(call.followBusy()){call.followPending=null;return call.setFollowing(false);}
                call.followKey=key;state.followDenied=false;call.followSection=null;call.followOpenDialog=null;
                call.applyingFollow=true;
                if(call.wide())state.panel=state.current;
                try{call.vm.setUrl(key,null,()=>call.followLocate());}finally{call.applyingFollow=false;}
                call.followLocate();
            }catch(_){
                if(sequence===call.followSequence && state.following){state.followDenied=true;call.followKey=key;call.followMarker?.remove();call.followMarker=null;}
            }finally{if(sequence===call.followSequence)call.followPending=null;}
        },
        inkTimers:new Map(),
        clearInk() {
            call.inkTimers.forEach(clearTimeout);call.inkTimers.clear();
            state.inkStrokes=[];moqui.ink?.embedded(null,[]);
        },
        drawInk(action, fields) {
            if (state.current && call.shareKind(state.stage.kind)) call.send({rtc:"ink",action,...fields,id:call.nextId++,
                callSessionId:state.current,callLegId:state.legId});
        },
        syncEmbeddedInk() {
            const enabled=state.capture?.ownTab && state.stage.kind==="screen" && state.stage.callLegId===state.legId;
            const target=enabled ? (state.capture.crop ? call.captureTarget() : root.document.body) : null;
            moqui.ink?.embedded(target,state.inkStrokes,call.screenStream?.getVideoTracks()[0]);
            // a window or screen shared from the desktop app: the strokes on its overlay, over what is shared
            if(call.overlayShown)root.moquiDesktop?.captureInk?.(state.inkStrokes.map(({id,kind,tool,color,width,points})=>({id,kind,tool,color,width,points})));
        },
        inkFrame(frame) {
            if (!call.shareKind(state.stage.kind) || frame.inkEpoch!==state.stage.inkEpoch) return;
            if (frame.action==="snapshot") {
                if (state.stage.callLegId===state.legId && !call.guest && !call.snapshotPending) {
                    const video=root.document.querySelector(".m-present-preview video");
                    // a snapshot puts a board on the stage in place of the share: the presenter decides when another asks
                    const asked=frame.from && frame.from!==state.legId;
                    const text=t("{name} asks to put a snapshot of your share on a board, in place of the share. Allow it?")
                        .replace("{name}",call.nameOf(frame.from));
                    const allowed=!asked ? Promise.resolve(true) : moqui.confirmAction ? moqui.confirmAction(text) : Promise.resolve(root.confirm(text));
                    if(video)allowed.then(ok=>ok && state.stage.callLegId===state.legId ? call.snapshotBoard(video) : null)
                        .catch(error=>{state.error=String(error.message || error);});
                }
                return;
            }
            if (frame.action==="clear") call.clearInk();
            if (frame.action==="pin") {
                const stroke=state.inkStrokes.find(s=>s.id===frame.strokeId);
                if (stroke) stroke.pinned=true;
                clearTimeout(call.inkTimers.get(frame.strokeId));call.inkTimers.delete(frame.strokeId);
            }
            if (frame.action==="stroke" && frame.stroke) {
                const s={...frame.stroke,startedAt:Date.now()-Math.max(0,Number(frame.ageMs) || 0)};
                clearTimeout(call.inkTimers.get(s.id));
                state.inkStrokes=state.inkStrokes.filter(old=>old.id!==s.id).concat([s]);
                if (!s.pinned) call.inkTimers.set(s.id,setTimeout(()=>{
                    state.inkStrokes=state.inkStrokes.filter(old=>old.id!==s.id);call.inkTimers.delete(s.id);call.syncEmbeddedInk();
                },Math.max(0,(s.kind==="laser"?600:5000)-(Date.now()-s.startedAt))));
            }
            call.syncEmbeddedInk();
        },
        async snapshotBoard(video) {
            if (call.snapshotPending || call.guest || !video) return;
            const session=state.current,leg=state.stage.callLegId;
            if(state.stage.inkEmbedded && leg!==state.legId){call.drawInk("snapshot");return;}
            call.snapshotPending=true;
            try {
                const {frame,scene}=await moqui.ink.snapshot(video,state.inkStrokes.slice(),state.stage.inkEmbedded);
                if(session!==state.current || leg!==state.stage.callLegId || !call.shareKind(state.stage.kind))return;
                const form=new FormData();
                form.append("callSessionId",session);form.append("pageName",t("Presentation snapshot"));
                form.append("frameFile",frame,"capture.png");form.append("scene",JSON.stringify(scene));
                if(moqui.sessionToken)form.append("moquiSessionToken",moqui.sessionToken);
                const result=await call.request("snapshotBoard",form,"POST",true);
                if(!result.wikiPageId)throw new Error(result.errors || t("The snapshot could not be saved"));
                if(session===state.current)await call.requestPresentation("board",result.wikiPageId);
            } finally {call.snapshotPending=false;}
        },
        stageFrame(frame) {
            if (!frame.stage || !Number.isSafeInteger(frame.revision) || frame.revision < state.stageRevision) return;
            if (state.stage.callLegId!==frame.stage.callLegId || state.stage.kind!==frame.stage.kind || state.stage.inkEpoch!==frame.stage.inkEpoch ||
                (state.stage.inkMode && frame.stage.inkMode==="off")) call.clearInk();
            state.stageRevision = frame.revision;
            // a stage change moves the call's revision and pushes no new view: the call's actions (add, transfer, hold,
            // merge) send the view's revision, which the server would refuse as stale until the next view came
            const view = state.calls[state.current];
            if (view && frame.revision > Number(view.revision || 0)) view.revision = frame.revision;
            const old=state.stage;
            state.stage = frame.stage;
            // the one taken over is told who took the stage (a host's Stop is no take over: the stage is then empty)
            if (old.callLegId===state.legId && frame.stage.callLegId && frame.stage.callLegId!==state.legId)
                moqui.notifyMessages?.([{type:"info",message:t("{name} took over the stage").replace("{name}",call.nameOf(frame.stage.callLegId))}]);
            if(old.kind!==frame.stage.kind || old.callLegId!==frame.stage.callLegId || old.followEpoch!==frame.stage.followEpoch){
                call.followStart(frame.stage);
                if(frame.stage.kind!=="browser")state.presenterPage=null;
                if(!call.native && (old.kind==="follow" || frame.stage.kind==="follow")){
                    // A picker opened on the earlier stage cannot become guest video after its consent returns.
                    if(state.picking)++call.captureEpoch;
                    if(state.sharing)call.stopShare(false);
                }
            }
            state.shareMode = frame.shareModeEnumId || state.shareMode;
            if (state.stage.callLegId === state.legId && state.sharing && call.screenStream) {
                const onStage = ["screen","follow","browser"].includes(state.stage.kind);
                call.screenStream.getTracks().forEach(track=>{ track.enabled=onStage; });
            }
            // the sharer said no here: the server has it, or is told again
            if (state.lookOff && state.stage.callLegId === state.legId && state.stage.assistLook) {
                if (state.stage.assistLook === "off") state.lookOff = false;
                else call.setLook(false);
            }
            if (call.native) call.nativeStageFrame();
            // the presenter's call tab keeps its capture of the content tab off the stage: a host's Stop pauses the agent,
            // and the stage comes back to the same capture
            else if (call.presenterTab) state.presenterPage = null;
            else if (state.stage.callLegId !== state.legId || !["screen","board","follow","browser"].includes(state.stage.kind)) {
                call.captureEpoch++;
                if (state.sharing || call.screenStream) call.stopShare(false);
            }
            call.chooseLayers();
        },
        async requestPresentation(kind = "screen", wikiPageId) {
            if(kind==="follow" && (call.guest || !call.followPath(root.location.href)))return;
            const prev = state.stage.callLegId;
            const view = state.calls[state.current];
            const host = !!view && view.participants.some(p => p.userId && p.userId === call.me && p.role === "host");
            // only a host takes over from a host (CallStage.js): no confirmation that would be refused
            const hostPresents = !!view && view.participants.some(p => p.role === "host" && (p.legs || []).some(l => l.callLegId === prev));
            if (prev && prev !== state.legId && !host && hostPresents && state.shareMode !== "CsmAsk") {
                state.error = t("Only a host may take over from a host");
                return;
            }
            if (prev && prev !== state.legId && !host && state.shareMode !== "CsmAsk") {
                const text = t("Take over from {name}?").replace("{name}",call.nameOf(prev));
                const ok = moqui.confirmAction ? await moqui.confirmAction(text) : root.confirm(text);
                if (!ok || prev !== state.stage.callLegId) return;
            }
            if (call.direct) {
                call.afterRelayStage = {callSessionId:state.current, previous:prev,kind,wikiPageId};
                await call.toRelay("share");
                return;
            }
            call.stageCommand(prev && (host || state.shareMode !== "CsmAsk") ? "take" : "ask", {previousLegId:prev || undefined,kind,wikiPageId});
        },
        captureOptions(surface, motion, controller) {
            const tab = surface === "tab";
            const opts = {audio:true, video:{frameRate:{ideal:motion ? 30 : 15},displaySurface:tab ? "browser" : "window"},
                systemAudio:"exclude", surfaceSwitching:"include", selfBrowserSurface:tab ? "include" : "exclude", preferCurrentTab:tab};
            if (controller) opts.controller = controller;
            return opts;
        },
        async cropCapture(track, target) {
            if (!target) return "";
            for (const [factory, method, label] of [[root.RestrictionTarget,"restrictTo","element"],[root.CropTarget,"cropTo","region"]]) {
                if (!factory || !factory.fromElement || typeof track[method] !== "function") continue;
                try {
                    const restriction = await factory.fromElement(target);
                    await track[method](restriction);
                    return label;
                } catch (_) { /* An unselected tab, or Element Capture unavailable: try Region Capture. */ }
            }
            return "";
        },
        captureTarget() {
            // The shell's main page survives navigation and is a sibling of overlays and
            // the call drawer. A camera tile may disappear as soon as the stage changes.
            const page = root.document.querySelector("#m-canvas .q-page:not([style*='display: none'])");
            if (page) {
                page.style.isolation = "isolate";
                return page;
            }
            return root.document.querySelector(".m-whiteboard") || null;
        },
        async shareScreen(surface, motion) {
            const media = root.navigator && root.navigator.mediaDevices, pc = call.pc;
            const follow=state.stage.kind==="follow";
            if (follow && (surface!=="tab" || call.direct || call.guest))return false;
            if (!pc || !media || !media.getDisplayMedia || state.sharing || state.picking ||
                state.stage.callLegId !== state.legId || (!follow && state.stage.kind !== "screen")) return false;
            const epoch = ++call.captureEpoch;
            let stream;
            state.picking = true;
            try {
                const controller = root.CaptureController ? new root.CaptureController() : null;
                const opts=call.captureOptions(surface,motion,controller);
                if(follow){opts.audio=false;opts.surfaceSwitching="exclude";}
                stream = await call.displayMedia(media,opts,surface,motion);
                if (controller && surface !== "tab" && controller.setFocusBehavior) {
                    try { controller.setFocusBehavior("no-focus-change"); } catch (_) { /* optional */ }
                }
                const video = stream.getVideoTracks()[0], audio = stream.getAudioTracks()[0];
                if (!video || pc !== call.pc || epoch !== call.captureEpoch) return false;
                video.contentHint = motion ? "motion" : "detail";
                const tab = video.getSettings && video.getSettings().displaySurface === "browser";
                if (tab && surface === "tab" && call.vm?.currentPathList?.at(-1) === "Call" && !call.guest) {
                    // Keep the app content on the shared tab and the controls beside it.
                    call.vm.setUrl(call.appRoot() + "/Home");
                    if (call.wide()) state.panel = state.current;
                    if (root.Vue) await root.Vue.nextTick();
                }
                const crop = tab && surface === "tab" ? await call.cropCapture(video, call.captureTarget()) : "";
                if (epoch !== call.captureEpoch) return false;
                call.screenStream = stream;
                call.captureController = controller;
                state.capture = {surface:tab ? "tab" : "window", crop, audio:!!audio,
                    ownTab:!!crop || !!(tab && call.captureHandle && video.getCaptureHandle?.()?.handle === call.captureHandle)};
                if(follow && !state.capture.ownTab)throw new Error(t("Choose this tab to show it to guests"));
                for (const [track, name] of [[video,"screenTx"],[follow?null:audio,"screenAudioTx"]]) {
                    if (!track) continue;
                    const reuse = call[name];
                    if (reuse && reuse.currentDirection !== "stopped") {
                        await reuse.sender.replaceTrack(track);
                        reuse.direction = "sendonly";
                    } else {
                        call[name] = pc.addTransceiver(track,{direction:"sendonly",streams:[stream]});
                        if (call.keysOn(state.current)) moqui.callKeys.attachSender(call[name].sender,track.kind);
                    }
                    if (epoch !== call.captureEpoch || pc !== call.pc) return false;
                }
                const sender = call.screenTx.sender;
                if (sender.getParameters && sender.setParameters) {
                    const params = sender.getParameters();
                    params.degradationPreference = motion ? "maintain-framerate" : "maintain-resolution";
                    try { await sender.setParameters(params); } catch (_) { /* Browser has no degradation preference. */ }
                }
                if (epoch !== call.captureEpoch || pc !== call.pc) return false;
                video.onended = () => call.stopShare(!follow);
                state.sharing = true;
                // the desktop app's overlay over a shared window or screen, where it knows the place (capture.rs)
                if (!follow && !state.capture.ownTab && root.moquiDesktop?.captureOverlay)
                    root.moquiDesktop.captureOverlay(call.captureSource?.bounds || null).then(shown=>{call.overlayShown=shown && state.sharing;call.syncEmbeddedInk();});
                if (!follow && state.capture.ownTab) {
                    await moqui.loadScript("/js/WebrootInk.js",null,()=>!!moqui.ink);
                    call.syncEmbeddedInk();call.stageCommand("inkSurface",{embedded:true});
                }
                return await call.renegotiate("screen");
            } catch (error) {
                if (error.name !== "NotAllowedError" && epoch === call.captureEpoch) state.error = String(error.message || error);
                if (epoch === call.captureEpoch) call.stopShare(!follow);
                return false;
            } finally {
                if (!state.sharing || stream !== call.screenStream) stream?.getTracks().forEach(track => track.stop());
                state.picking = false;
            }
        },
        // The capture: the browser's picker, or in the macOS app (whose webview has none) the app's list of displays and
        // windows (moqui-desktop capture.rs), the one picked asked for by its desktop media id. Cancelled is
        // NotAllowedError, as the browser's picker answers.
        async displayMedia(media,opts,surface,motion) {
            const host=root.moquiDesktop;
            if(!host?.captureSources)return media.getDisplayMedia(opts);
            const cancelled=()=>Object.assign(new Error(t("Sharing was cancelled")),{name:"NotAllowedError"});
            const sources=(await host.captureSources()) || [];
            const items=sources.filter(s=>surface!=="tab" || s.screen).map(s=>({label:(s.screen?"🖥 ":"🗔 ")+s.name,value:s.id}));
            if(!items.length)throw new Error(t("There is no screen or window to share"));
            const open=root.Quasar?.Dialog ? o=>root.Quasar.Dialog.create(o) : null;
            if(!open)throw new Error(t("Sharing is not available here"));
            const id=await new Promise(resolve=>open({title:t("Share the screen"),message:t("Choose a screen or a window"),
                options:{type:"radio",model:items[0].value,items},cancel:true,persistent:false})
                .onOk(resolve).onCancel(()=>resolve(null)).onDismiss(()=>resolve(null)));
            if(!id)throw cancelled();
            const chosen=await host.captureChoose(id);
            call.captureSource=chosen || null;
            return media.getUserMedia({audio:false,video:{mandatory:{chromeMediaSource:"desktop",chromeMediaSourceId:id,
                maxFrameRate:motion?30:15}}});
        },
        // ---- the mobile app's native screen share (plans/archive/Comms-Whiteboard.md §3.6): Android's WebView cannot capture the
        // screen, so the app does (MediaProjection, a VP8 encoder) and sends it from its Rust (str0m) as a screen leg of
        // this participant (add#ScreenLeg), which this page signals for on its own socket: the leg's join, the media
        // server's answer and offers, the stage asked with the leg, its publish, and its leave. The app holds no
        // credential of its own for it; the server checks the leg is this socket user's.
        nativeShareSupported() { return !!root.moquiDesktop?.screenStart && !root.navigator?.mediaDevices?.getDisplayMedia; },
        // an encrypted call's native share: the app seals its frames (SFrame) with keys this page's call keys make
        nativeSealSupported() { return !!root.moquiDesktop?.screenKey && !!moqui.callKeys?.addSender; },
        isScreenLeg(legId) {
            const view = state.calls[state.current];
            return !!legId && !!view && (view.participants || []).some((p) => (p.legs || []).some((leg) => leg.callLegId === legId && leg.type === "screen"));
        },
        async shareNative() {
            const host = root.moquiDesktop, id = state.current, view = state.calls[id];
            if (!host?.screenStart || !id || !call.pc || call.native || state.picking) return false;
            // an encrypted call's screen comes sealed with the leg's own keys, which this page's call keys make and send;
            // an app without SFrame cannot (the server refuses it too)
            const sealed = !!(view && view.e2ee);
            if (sealed && (!call.nativeSealSupported() || !call.keysOn(id))) {
                state.error = t("Sharing the phone screen in an end-to-end encrypted call needs a newer app");
                return false;
            }
            const prev = state.stage.callLegId;
            if (!(await call.confirmTakeover(prev))) return false;
            // a direct call moves to the media server first, as a browser's share does; the share goes on once joined there
            if (call.direct) {
                call.afterRelayNative = id;
                await call.toRelay("share");
                return false;
            }
            const share = call.native = {callSessionId:id, legId:null, mid:null, prev, asked:false, published:false, sealed};
            state.picking = true;
            try {
                if (!(await host.screenStart())) throw new Error(t("The screen could not be shared"));
                // the system's consent each time: the page waits (it is paused while the dialog is up)
                const consent = await call.nativeConsent();
                if (call.native !== share) return false;
                if (consent !== "sharing") {
                    call.endNative(false);
                    return false;
                }
                const made = await call.request("addScreenLeg", {callSessionId:id, callLegId:state.legId, sframe:sealed});
                if (call.native !== share) return false;
                if (!made.callLegId) throw new Error(made.errors || t(made.reasonCode || "The screen could not be shared"));
                share.legId = state.screenLegId = made.callLegId;
                call.screenLegIds = (call.screenLegIds || []).concat([made.callLegId]);
                const offer = await host.screenOffer(sealed);
                if (call.native !== share) return false;
                // its keys: the app sends nothing until the first comes (the roster with the leg makes it)
                if (sealed) moqui.callKeys.addSender(share.legId, (k) => call.native === share ? host.screenKey(k) : null);
                share.mid = (offer.match(/a=mid:(\S+)/) || [])[1] || null;
                call.send({rtc:"join", callSessionId:id, callLegId:share.legId, sdp:offer, id:call.nextId++});
                state.sharing = true;
                state.capture = {surface:"phone", crop:"", audio:false, ownTab:false};
                return true;
            } catch (err) {
                if (call.native === share) {
                    state.error = String((err && err.message) || err);
                    call.endNative(true);
                }
                return false;
            } finally {
                state.picking = false;
            }
        },
        // the capture's state once the system's consent is answered: sharing, refused, or ended
        async nativeConsent() {
            const until = Date.now() + 120000;
            while (Date.now() < until) {
                const status = await root.moquiDesktop.screenStatus().catch(() => null);
                const capture = status && status.capture && status.capture.state;
                if (capture && capture !== "asking") return capture;
                await new Promise((resolve) => setTimeout(resolve, 250));
            }
            return "timeout";
        },
        // the screen leg's own frames (onFrame): its answer and the media server's offers to the app, its refusals
        nativeFrame(frame) {
            const share = call.native, host = root.moquiDesktop;
            if (!share || frame.callLegId !== share.legId || !host) return null;
            switch (frame.rtc) {
                case "joined":
                    return host.screenAnswer(frame.sdp).then(() => call.nativeAsk(share), (err) => {
                        state.error = String((err && err.message) || err);
                        call.endNative(true);
                    });
                case "offer":
                    return host.screenRemoteOffer(frame.sdp).then((sdp) => call.send({rtc:"answer", callSessionId:share.callSessionId,
                        callLegId:share.legId, offerId:frame.offerId, sdp}), () => null);
                case "ack":
                case "stage":
                    if (frame.stage) call.stageFrame(frame);
                    return null;
                case "error":
                    if (frame.code === "staleGeneration") return null;
                    state.error = t(frame.message || frame.code);
                    call.endNative(true);
                    return null;
                case "ended":
                    call.endNative(false);
                    return null;
                default:
                    return null;
            }
        },
        // the stage, asked with the screen leg once its media connects: the stage names it as this participant's share
        nativeAsk(share) {
            if (call.native !== share) return;
            const view = state.calls[state.current];
            const host = !!view && view.participants.some((p) => p.userId && p.userId === call.me && p.role === "host");
            const prev = state.stage.callLegId && state.stage.callLegId !== share.legId ? state.stage.callLegId : null;
            call.send({rtc:"stage", action:prev && (host || state.shareMode !== "CsmAsk") ? "take" : "ask", kind:"screen", id:call.nextId++,
                callSessionId:share.callSessionId, callLegId:share.legId, previousLegId:prev || undefined});
        },
        // each stage: the leg's video is published once the stage names it; the share ends when the stage goes to another
        // (taken over, a host's Stop) or its request is lowered
        nativeStageFrame() {
            const share = call.native;
            if (!share || !share.legId) return;
            const onStage = state.stage.callLegId === share.legId && state.stage.kind === "screen";
            const asking = (state.stage.requests || []).includes(share.legId);
            if (onStage && !share.published) {
                share.published = true;
                call.send({rtc:"publish", callSessionId:share.callSessionId, callLegId:share.legId, mid:share.mid, source:"screen"});
            }
            if (onStage || asking) share.asked = true;
            else if (share.asked) call.endNative(true);
        },
        // the share ends here: the app's capture and leg, and (release) the screen leg at the server, which takes it off
        // the stage; a page leaving its call needs no release (the screen leg ends with its page leg)
        endNative(release) {
            const share = call.native;
            if (!share) return Promise.resolve(false);
            call.native = null;
            state.screenLegId = null;
            state.sharing = false;
            state.capture = null;
            if (share.sealed && share.legId) moqui.callKeys?.dropSender?.(share.legId);
            if (release && share.legId) call.send({rtc:"leave", callSessionId:share.callSessionId, callLegId:share.legId, id:call.nextId++});
            return Promise.resolve(root.moquiDesktop?.screenStop?.()).catch(() => null).then(() => true);
        },
        // the app tells the page its capture or leg ended (its notification's Stop, the system's stop, the connection lost)
        nativeScreen(info) {
            if (info && info.state === "ended" && call.native) call.endNative(true);
        },
        // a take over of a presenter who is not this page asks first, as requestPresentation does; whether to go on
        async confirmTakeover(prev) {
            if (!prev || prev === state.legId || prev === state.screenLegId) return true;
            const view = state.calls[state.current];
            const host = !!view && view.participants.some(p => p.userId && p.userId === call.me && p.role === "host");
            const hostPresents = !!view && view.participants.some(p => p.role === "host" && (p.legs || []).some(l => l.callLegId === prev));
            if (host || state.shareMode === "CsmAsk") return true;
            if (hostPresents) {
                state.error = t("Only a host may take over from a host");
                return false;
            }
            const text = t("Take over from {name}?").replace("{name}",call.nameOf(prev));
            const ok = moqui.confirmAction ? await moqui.confirmAction(text) : root.confirm(text);
            return !!ok && prev === state.stage.callLegId;
        },
        async stopShare(release = true) {
            if (call.native) return call.endNative(true);
            ++call.captureEpoch;
            if (release && state.stage.callLegId === state.legId) call.stageCommand("stop");
            moqui.ink?.embedded(null,[]);
            if (call.overlayShown) { call.overlayShown=false; root.moquiDesktop?.captureOverlayClose?.(); }
            call.captureSource = null;
            const hadCapture = !!call.screenStream;
            if (call.screenStream) call.screenStream.getTracks().forEach(track => {track.onended=null;track.stop();});
            call.screenStream = null;
            call.captureController = null;
            state.capture = null;
            state.sharing = false;
            for (const tx of [call.screenTx,call.screenAudioTx]) {
                if (tx && tx.currentDirection !== "stopped") {
                    tx.direction = "inactive";
                    await tx.sender.replaceTrack(null).catch(() => {});
                }
            }
            return hadCapture && call.renegotiate(null);
        },
        // the page's own offer (a track added or stopped: a screen share, the camera); its answer comes as an "answer" frame
        renegotiate(source, tx) {
            const pc = call.pc;
            if (!pc) return Promise.resolve(false);
            if (call.direct) return call.directOffer().then(() => true);
            const sent = tx || call.screenTx;
            call.chain = (call.chain || Promise.resolve()).then(() => {
                call.pendingOffer = true;
                return pc.createOffer().then((offer) => pc.setLocalDescription(offer)).then(() => {
                    if (source && sent && sent.mid)
                        call.send({ rtc: "publish", callSessionId: state.current, callLegId: state.legId, mid: sent.mid, source });
                    if (source === "screen" && call.screenAudioTx?.sender.track && call.screenAudioTx.mid != null)
                        call.send({rtc:"publish",callSessionId:state.current,callLegId:state.legId,mid:call.screenAudioTx.mid,source:"screenAudio"});
                    call.send({ rtc: "offer", callSessionId: state.current, callLegId: state.legId, sdp: pc.localDescription.sdp, id: call.nextId++ });
                });
            }).catch((err) => { call.pendingOffer = false; console.warn("call renegotiation failed", err); });
            return call.chain.then(() => true);
        },

        toggleHand() {
            state.hand = !state.hand;
            state.handOrder = 0;
            call.send({ rtc: "hand", callSessionId: state.current, callLegId: state.legId, raised: state.hand });
        },
        sendReaction(emoji) {
            call.send({ rtc: "reaction", callSessionId: state.current, callLegId: state.legId, emoji });
            state.myReaction = emoji;
            setTimeout(() => { if (state.myReaction === emoji) state.myReaction = null; }, 3000);
        },

        toggleMute() {
            const stream = state.localStream;
            // joined to listen: the microphone is asked for now
            if (state.listenOnly) { call.addAudio(); return; }
            if (!stream) return;
            state.muted = !state.muted;
            call.applyMic();
            call.sendMute();
        },
        // The microphone's tracks on or off: off while muted, and with push-to-talk off but while the talk key or
        // button is held (plans/archive/Autofill-Tools.md §3.9). A press sends no mute frame: the others see the microphone on
        // and hear silence between, as an encrypted call's off track sends.
        applyMic() {
            const stream = state.localStream;
            const on = !state.muted && (!call.pushToTalk() || state.talking);
            if (stream) stream.getAudioTracks().forEach((track) => (track.enabled = on));
            call.watchSpeech();
            call.hostStatus();
        },
        // push-to-talk: the call setting beside joinMuted, this browser's; never a guest's, whose call has no such button
        TALK_TAIL_MS: 300,
        talkTail: null,
        pushToTalk() {
            return !!state.settings.pushToTalk && !call.guest;
        },
        // the talk key or button down: the microphone on at once (a release's tail still running goes on)
        talkDown() {
            if (!call.pushToTalk() || !state.current) return;
            if (state.listenOnly) { call.addAudio(); return; }
            if (call.talkTail) {
                clearTimeout(call.talkTail);
                call.talkTail = null;
            }
            state.talkHint = false;
            // a mute from elsewhere (picture-in-picture, the app) is let go: holding to talk is the wish to talk
            if (state.muted) {
                state.muted = false;
                call.sendMute();
            }
            if (state.talking) return call.applyMic();
            state.talking = true;
            call.applyMic();
        },
        // and up: off after a short tail, so the end of a word is not cut
        talkUp() {
            if (!state.talking || call.talkTail) return;
            call.talkTail = setTimeout(() => {
                call.talkTail = null;
                state.talking = false;
                call.applyMic();
            }, call.TALK_TAIL_MS);
        },
        // push-to-talk turned on or off in a call: off, the microphone stays off (muted) until the user unmutes; on,
        // the call is unmuted and the microphone off until held
        pushToTalkChanged() {
            if (call.talkTail) clearTimeout(call.talkTail);
            call.talkTail = null;
            state.talking = false;
            state.talkHint = false;
            if (state.listenOnly) return;
            state.muted = !call.pushToTalk();
            call.applyMic();
            call.sendMute();
        },
        // Space talks while held, with push-to-talk, while the call's UI has the keys: the focus on the page itself or in
        // a call's view (under [data-call-keys]), never in a field. Other keys and Space with a modifier are the page's.
        talkKey(event) {
            if (event.key !== " " || event.ctrlKey || event.metaKey || event.altKey || !call.pushToTalk() || !state.current || state.listenOnly) return;
            const doc = root.document;
            const target = event.target;
            const owned = target === doc.body || target === doc.documentElement || !!(target && target.closest && target.closest("[data-call-keys]"));
            if (!owned || (target.closest && target.closest("input, textarea, select, [contenteditable]:not([contenteditable='false'])"))) return;
            event.preventDefault();
            if (event.type === "keydown") call.talkDown();
            else call.talkUp();
        },
        // with push-to-talk, a hint when the user speaks while the key is up: the microphone heard on a copy of its
        // track, which stays on while the sent one is off
        speech: null,
        hintTimer: null,
        watchSpeech() {
            const stream = state.localStream;
            const want = call.pushToTalk() && !!state.current && !state.muted && !!stream && stream.getAudioTracks().length > 0;
            if (!want) {
                call.stopSpeechWatch();
                return;
            }
            const Ctx = root.AudioContext || root.webkitAudioContext;
            const track = stream.getAudioTracks()[0];
            if (call.speech || !Ctx || !root.MediaStream || typeof track.clone !== "function") return;
            try {
                const copy = track.clone();
                copy.enabled = true;
                const ctx = new Ctx();
                const analyser = ctx.createAnalyser();
                ctx.createMediaStreamSource(new root.MediaStream([copy])).connect(analyser);
                const data = new Uint8Array(analyser.fftSize);
                let loud = 0;
                const timer = setInterval(() => {
                    analyser.getByteTimeDomainData(data);
                    let peak = 0;
                    for (const v of data) peak = Math.max(peak, Math.abs(v - 128));
                    loud = !state.talking && peak > 24 ? loud + 1 : 0;
                    if (loud >= 4) {
                        loud = 0;
                        call.speakingWhileOff();
                    }
                }, 150);
                call.speech = { copy, ctx, timer };
            } catch (e) {
                /* no audio graph here: no hint */
            }
        },
        stopSpeechWatch() {
            const speech = call.speech;
            if (!speech) return;
            call.speech = null;
            clearInterval(speech.timer);
            try { speech.copy.stop(); } catch (e) { /* stopped */ }
            try { speech.ctx.close(); } catch (e) { /* closed */ }
        },
        speakingWhileOff() {
            state.talkHint = true;
            if (call.hintTimer) clearTimeout(call.hintTimer);
            call.hintTimer = setTimeout(() => (state.talkHint = false), 4000);
        },
        // The desktop app's call controls (src/tools/call.rs: its mini window, its global key) hear the microphone and
        // who speaks, once for each change, and ask for what the call's own buttons do.
        toldStatus: null,
        hostStatus() {
            const host = root.moquiDesktop;
            if (!host || typeof host.callStatus !== "function" || !state.current) return;
            const speaker = state.speaker && state.speaker !== state.legId ? call.nameOf(state.speaker) || "" : "";
            const status = { muted: !!state.muted, pushToTalk: call.pushToTalk(), talking: !!state.talking, speaker, since: state.startedAt || null };
            const told = state.current + JSON.stringify(status);
            if (told === call.toldStatus) return;
            call.toldStatus = told;
            try {
                Promise.resolve(host.callStatus(state.current, status)).catch(() => null);
            } catch (e) {
                /* an app that does not know it */
            }
        },
        hostAction(action) {
            if (!state.current) return;
            if (action === "mute" || action === "unmute") {
                if (state.muted !== (action === "mute")) call.toggleMute();
            } else if (action === "toggle") call.toggleMute();
            else if (action === "leave") call.leave();
            // the app's and a headset's talk key are pressed with any program in front: they open no microphone (the page's own
            // talk button does, for one who joined to listen)
            else if (action === "talk-down") { if (!state.listenOnly) call.talkDown(); }
            else if (action === "talk-up") call.talkUp();
        },
        toggleCamera() {
            const stream = state.localStream;
            if (!stream || !stream.getVideoTracks().length) return;
            state.cameraOff = !state.cameraOff;
            stream.getVideoTracks().forEach((track) => (track.enabled = !state.cameraOff));
            call.sendMute();
        },
        sendMute() {
            call.send({ rtc: "mute", callSessionId: state.current, callLegId: state.legId, audioMuted: state.muted, cameraOff: state.cameraOff });
        },

        // Leaves the media (the services hear of it from leave#Call or the socket); the call's state stays in the store.
        // How loud each one is heard stays with the call until it ended (on hold, left and joined again).
        // reason: held (call waiting) and switched keep the side panel for what comes next.
        hangUp(reason) {
            if (state.current) call.lastLeg = { callSessionId: state.current, legId: state.legId };
            if (state.current && (reason === "left" || reason === "moved")) call.left.add(state.current);
            if (call.native) call.endNative(false);
            call.screenLegIds = [];
            call.afterRelayNative = null;
            if (reason !== "held" && reason !== "switched") state.panel = null;
            call.closePip();
            call.asking = {};
            call.cameraTx = null;
            state.videoPrompt = null;
            if (state.current) delete state.recordingOf[state.current];
            if (state.current && reason === "ended") delete state.volumes[state.current];
            if (state.current) call.hostCallState(state.current, reason === "held" ? "held" : "left");
            // the socket's binding of a call this page is done with goes (a held call's stays; a guest's socket is its own)
            if (state.current && state.legId && reason !== "held" && !call.guest) {
                call.send({ rtc: "release", callSessionId: state.current, callLegId: state.legId });
            }
            if (moqui.callKeys && moqui.callKeys.state.active) moqui.callKeys.end();
            if (call.guest) {
                call.guest.close();
                call.guest = null;
            }
            if (call.unsubscribe) {
                call.unsubscribe();
                call.unsubscribe = null;
            }
            if (call.pc) {
                try { call.pc.close(); } catch (e) { /* closed */ }
                call.pc = null;
            }
            call.endDirect();
            ++call.captureEpoch;
            call.followReset();call.clearInk();
            state.stage = {kind:null,callLegId:null,requests:[]};
            state.stageRevision = -1;
            state.capture = call.captureController = call.afterRelayStage = call.screenAudioTx = null;
            state.shareMode = "CsmAnyone";
            state.picking = false;
            call.unwatch();
            if (state.localStream) state.localStream.getTracks().forEach((track) => track.stop());
            if (call.screenStream) call.screenStream.getTracks().forEach((track) => track.stop());
            call.stopSpeechWatch();
            if (call.talkTail) clearTimeout(call.talkTail);
            call.talkTail = null;
            call.toldStatus = null;
            if (call.sound) call.sound.release();
            call.sound = null;
            Object.assign(state, { current: null, legId: null, phase: "idle", localStream: null, remotes: {}, agents: {}, muted: false, listenOnly: false, talking: false, talkHint: false, cameraOff: false,
                quality: null, startedAt: 0, speaker: null, sharing: false, hand: false, handOrder: 0, myReaction: null, path: null, network: null });
            state.captions = { allowed: false, on: false, provider: "", local: false, unavailable: null, lines: [], assist: false, assistAllowed: false,
                transcript: null, transcriptAllowed: false, myTranscript: null, assistLook: false, assistLive: false, assistLiveAllowed: false, assistWith: null,
                // Assist watches (docs/ai/Assist.md, Watching a call): a host lets it, may let it, this user does, and what of theirs it sees now
                assistWatch: false, assistWatchAllowed: false, myWatch: true, watched: null };
            state.looks = [];
            state.lookOff = false;
            clearTimeout(call.lowerTimer);
            call.lowerAt = {};
            if (call.mixer) {
                try { call.mixer.close(); } catch (e) { /* closed */ }
                call.mixer = null;
            }
            call.trackSources = {};
            call.tracks = {};
            call.sentLayers = {};
            call.screenStream = null;
            call.screenTx = null;
        },

        // ---- a guest of a call link (the /call/<token> page): a socket of its own, the credential in its first frame ----
        joinAsGuest(options) {
            if (call.guest) call.guest.close();
            const guest = call.openGuestSocket(options.credential);
            guest.iceServers = options.iceServers || null;
            guest.recording = options.recording || null;
            guest.transcript = options.transcript || null;
            guest.files = options.files; guest.name = options.name;
            call.guest = guest;
            return guest.ready.then(() => call.join(options.callSessionId, options.callLegId, { video: options.video, stream: options.stream }));
        },
        openGuestSocket(credential) {
            const scheme = root.location.protocol === "https:" ? "wss://" : "ws://";
            const guest = { socket: null, queue: [], open: false, closed: false, tries: 0 };
            const listeners = new Map(), stateListeners = new Set();
            guest.registerListener = (topic, fn) => {
                if (!listeners.has(topic)) listeners.set(topic,new Set());
                listeners.get(topic).add(fn);
                return () => listeners.get(topic)?.delete(fn);
            };
            guest.onState = fn => {stateListeners.add(fn);return () => stateListeners.delete(fn);};
            guest.isOpen = () => guest.open;
            let readyResolve = null;
            let readyReject = null;
            guest.ready = new Promise((resolve, reject) => { readyResolve = resolve; readyReject = reject; });
            const connect = () => {
                const socket = moqui.openSocket(scheme + root.location.host + "/callws");
                guest.socket = socket;
                socket.onopen = () => socket.send(JSON.stringify({ rtc: "guestAuth", credential }));
                socket.onmessage = (event) => {
                    let frame = null;
                    try { frame = JSON.parse(event.data); } catch (err) { return; }
                    if (guest.open && frame && typeof frame.topic === "string" && frame.topic.startsWith("collab:")) {
                        listeners.get(frame.topic)?.forEach(fn=>fn(frame));
                        return;
                    }
                    if (!frame || !frame.rtc) return;
                    if (frame.rtc === "guestAuthed") {
                        const reconnect = guest.open === false && guest.tries > 0;
                        guest.open = true;
                        stateListeners.forEach(fn=>fn("open"));
                        guest.queue.splice(0).forEach((text) => socket.send(text));
                        readyResolve();
                        if (reconnect && state.current) call.rejoin();
                        return;
                    }
                    if (frame.rtc === "error" && !frame.callSessionId) {
                        state.error = t("This link no longer works.");
                        readyReject(new Error(frame.code || "refused"));
                        guest.closed = true;
                        return;
                    }
                    call.onFrame(frame);
                };
                socket.onclose = () => {
                    guest.open = false;
                    stateListeners.forEach(fn=>fn("closed"));
                    // a dropped socket comes back while the page is in the call: tried for a little over the minute the
                    // leg is kept (Calls.js RECONNECT_GRACE_MS), at most 5 s apart
                    if (!guest.closed && state.current && guest.tries < 15) {
                        guest.tries++;
                        state.phase = "reconnecting";
                        setTimeout(connect, Math.min(5000, 1000 * guest.tries));
                    }
                };
            };
            guest.send = (frame) => {
                if (frame.collab && !guest.open) return false;
                const text = JSON.stringify(frame);
                if (guest.open && guest.socket.readyState === 1) guest.socket.send(text);
                else guest.queue.push(text);
            };
            guest.close = () => {
                guest.closed = true;
                try { if (guest.socket) guest.socket.close(); } catch (err) { /* closed */ }
            };
            connect();
            return guest;
        },

        // ---- live captions (W6): the media node transcribes; anyone in the call turns them on or off ----
        // They went off, or the call this page was moved to has none, as somebody in it has an account without AI
        // (docs/ai/Guarded-Accounts.md)
        captionsGuarded() {
            Object.assign(state.captions, { on: false, unavailable: null, lines: [], assist: false, assistWith: null, transcript: null, myTranscript: null });
            moqui.notifyMessages([{ type: "info", message: t("Captions are off: someone in this call has an account without AI") }]);
        },
        loadCaptions(callSessionId) {
            if (call.guest || !callSessionId) return Promise.resolve(null);
            return call.request("captionState", { callSessionId }, "GET").then((json) => {
                if (state.current !== callSessionId) return json;
                const c = json.captions || {};
                if (state.captions.on && !c.on && json.reasonCode === "guardedInCall") call.captionsGuarded();
                Object.assign(state.captions, { allowed: !!c.allowed, on: !!c.on, provider: c.providerLabel || state.captions.provider, local: !!c.local,
                    assist: !!c.assist, assistAllowed: !!c.assistAllowed, assistLook: !!c.assistLook, assistLive: !!c.assistLive, assistLiveAllowed: !!c.assistLiveAllowed, assistWatch: !!c.assistWatch,
                    assistWatchAllowed: !!c.assistWatchAllowed, myWatch: json.myAssistWatch !== false, transcript: c.transcript || null, transcriptAllowed: !!c.transcriptAllowed,
                    myTranscript: json.myTranscriptConsent || null });
                if (!c.on) Object.assign(state.captions, { unavailable: null, lines: [] });
                (json.assistLooks || []).forEach((one) => call.noteLook(one));
                return json;
            }, () => null);
        },
        toggleCaptions() {
            const id = state.current;
            if (!id) return Promise.resolve({});
            return call.request(state.captions.on ? "stopCaptions" : "startCaptions", { callSessionId: id }).then((json) => {
                if (json.captions && state.current === id) {
                    state.captions.on = !!json.captions.on;
                    state.captions.assist = !!json.captions.assist;
                    state.captions.transcript = json.captions.transcript || null;
                    if (json.captions.providerLabel) state.captions.provider = json.captions.providerLabel;
                    if (!json.captions.on) Object.assign(state.captions, { unavailable: null, lines: [], myTranscript: null });
                }
                return json;
            });
        },
        // ---- Assist in calls (plans/archive/Machine-Learning.md §2.8): a host turns it on (captions with it) and
        // chooses the members who may ask it; it answers aloud and in the call's chat ----
        // live: it talks with who calls it by name, until they are quiet
        toggleAssist(live) {
            const id = state.current;
            if (!id) return Promise.resolve({});
            return call.request(state.captions.assist ? "stopCallAssist" : "startCallAssist", { callSessionId: id, live: live === true }).then((json) => {
                if (json.captions && state.current === id) {
                    Object.assign(state.captions, { on: !!json.captions.on, assist: !!json.captions.assist, assistLook: !!json.captions.assistLook, assistLive: !!json.captions.assistLive,
                        assistWatch: !!json.captions.assistWatch });
                    if (!json.captions.assist) state.captions.assistWith = null;
                    if (json.captions.providerLabel) state.captions.provider = json.captions.providerLabel;
                }
                return json;
            });
        },
        // ---- Assist looks at a shared screen when asked (docs/ai/Assist.md, A shared screen): a host lets it, the sharer may
        // turn it off for what they share, and everyone is told of each picture ----
        toggleAssistLook() {
            const id = state.current;
            if (!id) return Promise.resolve({});
            return call.request("setAssistLook", { callSessionId: id, look: !state.captions.assistLook }).then((json) => {
                if (json.captions && state.current === id) state.captions.assistLook = !!json.captions.assistLook;
                return json;
            });
        },
        // ---- Assist watches while it talks (docs/ai/Assist.md, Watching a call): a host lets it, each person may refuse for
        // their own camera and shares, and the media server asks one page at a time for a picture a second ----
        toggleAssistWatch() {
            const id = state.current;
            if (!id) return Promise.resolve({});
            return call.request("setAssistWatch", { callSessionId: id, watch: !state.captions.assistWatch }).then((json) => {
                if (json.captions && state.current === id) state.captions.assistWatch = !!json.captions.assistWatch;
                return json;
            });
        },
        // a no holds here at once, whatever the server has heard; when the server did not take it, it stays a no here
        allowWatch(on) {
            const id = state.current;
            if (!id || call.guest) return Promise.resolve({});
            if (!on) {
                state.captions.myWatch = false;
                call.watchRest();
            }
            return call.request("allowAssistWatch", { callSessionId: id, allow: !!on }).then((json) => {
                if (on && json.allowed && state.current === id) state.captions.myWatch = true;
                return json;
            });
        },
        watchRest() {
            state.captions.watched = null;
            moqui.callLook?.rest();
        },
        watchFrame(frame) {
            if (frame.leg !== state.legId || call.guest) return null;
            if (frame.action !== "from") return call.watchRest();
            if (!state.captions.myWatch) return null;
            state.captions.watched = frame.what;
            return moqui.loadScript("/js/WebrootCallLook.js", null, () => !!moqui.callLook).then(() => {
                // told to rest, or asked for the other, while it loaded
                if (state.captions.watched === frame.what) moqui.callLook.watch(frame.what);
            }).catch((err) => console.warn("call: Assist is shown no pictures", err));
        },
        // this user's own switch, which the server keeps for all they share in the call; a no holds here at once
        setLook(on) {
            state.lookOff = !on;
            call.stageCommand("assistLook", { mode: on ? "on" : "off" });
        },
        lookFrame(frame) {
            if (frame.action === "looks") (frame.looks || []).forEach((one) => call.noteLook(one));
            else if (frame.action === "looked" && call.noteLook(frame)) call.tellLook(frame);
            if (frame.action !== "ask" || call.guest || frame.leg !== state.legId) return null;
            return moqui.loadScript("/js/WebrootCallLook.js", null, () => !!moqui.callLook).then(() => moqui.callLook.answer(frame))
                .catch((err) => console.warn("call: a picture Assist asked for was not answered", err));
        },
        // A picture just taken. The one whose screen it is of is told until they say they read it, and outside the page
        // when they do not see it, as one who shows another window does not.
        tellLook(one) {
            const message = call.lookText(one), notify = root.Quasar?.Notify;
            if (one.leg !== state.legId || !notify) {
                moqui.notifyMessages?.([{ type: "info", message }]);
                return;
            }
            call.tellOutside(message, "call-look-" + one.id, state.current);
            // one notice, with how many of them were not read yet
            const earlier = call.unreadLooks, count = (earlier?.count || 0) + 1, unread = (call.unreadLooks = { count });
            earlier?.dismiss();
            unread.dismiss = notify.create({ type: "info", message, caption: count > 1 ? t("{count} pictures since you last said OK").replace("{count}", count) : undefined,
                timeout: 0, closeBtn: t("OK"), classes: "m-call-look-notice", onDismiss: () => { if (call.unreadLooks === unread) call.unreadLooks = null; } });
        },
        noteLook(one) {
            if (!one.id || state.looks.some((old) => old.id === one.id)) return false;
            state.looks = state.looks.concat([{ id: one.id, leg: one.leg, of: one.of, by: one.by, at: one.at }]).slice(-5);
            return true;
        },
        assistWithText() {
            const leg = state.captions.assistWith;
            return leg === state.legId ? t("Assist listens to you now: just speak") : t("Assist talks with {name} now").replace("{name}", call.nameOf(leg) || t("Someone"));
        },
        lookText(one) {
            const text = one.leg === state.legId ? t("{time}: Assist looked at your screen, {by} asked") : t("{time}: Assist looked at the screen of {name}, {by} asked");
            return text.replace("{time}", new Date(Number(one.at)).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }))
                .replace("{name}", one.of || t("Someone")).replace("{by}", one.by || t("Someone"));
        },
        setAssistDirector(callSessionId, callParticipantId, director) {
            return call.request("setAssistDirector", { callSessionId, callParticipantId, director: !!director });
        },
        // ---- a kept transcript (plans/archive/Machine-Learning.md §2.9): a host keeps one (captions with it); every leg is told who
        // keeps it and acknowledges or withdraws, a guest with its credential ----
        toggleTranscript() {
            const id = state.current;
            if (!id) return Promise.resolve({});
            return call.request(state.captions.transcript ? "stopCallTranscript" : "startCallTranscript", { callSessionId: id }).then((json) => {
                if (json.captions && state.current === id) {
                    Object.assign(state.captions, { on: !!json.captions.on, assist: !!json.captions.assist, transcript: json.captions.transcript || null });
                    if (json.captions.providerLabel) state.captions.provider = json.captions.providerLabel;
                    if (json.captions.transcript) call.loadCaptions(id);
                }
                return json;
            });
        },
        // The transcript's notice in words: the hosts keep it (D8), who turned it on, and why nothing is kept now
        transcriptText(c) {
            const kept = c && c.transcript;
            if (!kept) return "";
            const who = t("The hosts of this call keep a transcript of it ({name} turned it on).").replace("{name}", kept.keptBy || t("a host"));
            const mine = c.myTranscript || {};
            if (mine.withdrawn) return who + " " + t("You withdrew your consent: nothing more is kept while you are in the call.");
            if (kept.pauseReason === "withdrawn") return who + " " + t("Nothing is kept now: someone withdrew consent.");
            if (kept.pauseReason === "ack") return who + " " + t("It waits until everyone in the call acknowledges.");
            return who + " " + t("Staying in the call is consent.");
        },
        // ackTranscript or withdrawTranscript: this leg's answer, then the notice as everyone has it
        transcriptAction(name) {
            const id = state.current;
            if (!id) return Promise.resolve({});
            const asked = call.guest && call.guest.transcript ? call.guest.transcript(name) : call.request(name, { callSessionId: id });
            return asked.then((json) => {
                if (state.current !== id || !json) return json;
                if (json.transcript) state.captions.transcript = json.transcript;
                if (json.myConsent) state.captions.myTranscript = json.myConsent;
                return json;
            });
        },
        // ---- voice agents (docs/interfaces/Call-Agent.md) ----
        // A voice agent's frame: its played clock, or one of its worker's events (mouth shapes, clear, barge). An app
        // listens with onAgent(fn) and draws the agent with setAgentFace(fn).
        agentListeners: new Set(),
        agentFace: null,
        agentFrame(frame) {
            if (!frame.leg) return;
            const a = state.agents[frame.leg] || (state.agents[frame.leg] = { playedMs: 0, queuedMs: 0, at: 0, speaking: false });
            if (frame.clock) {
                Object.assign(a, { playedMs: Number(frame.clock.playedMs) || 0, queuedMs: Number(frame.clock.queuedMs) || 0,
                    at: root.performance ? root.performance.now() : Date.now() });
                a.speaking = a.queuedMs > 0;
            }
            // whom Assist talks with now, who needs no name while it does
            const event = frame.event || {};
            if (event.type === "live.began") state.captions.assistWith = event.leg;
            else if (event.type === "live.ended" && state.captions.assistWith === event.leg) state.captions.assistWith = null;
            for (const fn of call.agentListeners) {
                try { fn(frame); } catch (err) { console.warn("call agent listener failed", err); }
            }
        },
        // fn(frame) for each agent frame of the current call; the answer stops it
        onAgent(fn) {
            call.agentListeners.add(fn);
            return () => call.agentListeners.delete(fn);
        },
        // Where an agent leg's audio is now on its played clock (ms), as its last clock frame and the time since show;
        // what a talking face is timed by (less the audio's own delay, which the app knows best).
        agentPlayedMs(legId) {
            const a = state.agents[legId];
            if (!a || !a.at) return 0;
            const now = root.performance ? root.performance.now() : Date.now();
            return a.playedMs + Math.min(Math.max(0, now - a.at), a.queuedMs);
        },
        // fn(el, {legId, userId, name}) draws an agent in el (a call tile, the voice view) and answers a function that
        // takes it down; null puts the avatar back
        setAgentFace(fn) {
            call.agentFace = typeof fn === "function" ? fn : null;
            state.agentFaceVersion = (state.agentFaceVersion || 0) + 1;
        },
        isAgentLeg(legId) {
            const view = state.current ? state.calls[state.current] : null;
            return !!(view && (view.participants || []).some((p) => p.agent && (p.legs || []).some((l) => l.callLegId === legId && l.type === "agent")));
        },

        // A caption, a gap where one was dropped, or the captions' state: on (the notice), off, unavailable
        onCaption(frame) {
            const c = state.captions;
            if (frame.rtc === "captions") {
                if (frame.state === "on") {
                    const kept = frame.transcript || null;
                    // a transcript turned on anew: this leg's notice is new too
                    if (kept && (!c.transcript || !c.myTranscript) && !call.guest && state.current) call.loadCaptions(state.current);
                    Object.assign(c, { on: true, unavailable: null, provider: frame.provider || c.provider, local: frame.local != null ? !!frame.local : c.local,
                        stored: !!frame.stored, retentionDays: frame.retentionDays ?? null, assist: !!frame.assist, assistLive: !!frame.assistLive,
                        assistWatch: !!frame.assistWatch, transcript: kept });
                    if (!frame.assistWatch) call.watchRest();
                    if (!frame.assist) c.assistWith = null;
                    if (!kept) c.myTranscript = null;
                }
                else if (frame.state === "off") Object.assign(c, { on: false, assistWatch: false, watched: null, unavailable: null, lines: [], assist: false, assistWith: null, transcript: null, myTranscript: null });
                else if (frame.state === "unavailable") c.unavailable = frame.reason === "overloaded" ? t("the call's media server is busy") : t("the speech service is not working");
                return;
            }
            c.on = true;
            if (!frame.gap) c.unavailable = null;
            const name = frame.leg === state.legId ? t("You")
                : (call.legAndPerson(frame.leg).leg || {}).tab || call.isOwnLeg(frame.leg) || !frame.name ? call.nameOf(frame.leg) : frame.name;
            c.lines.push({ key: frame.leg + ":" + frame.seq, leg: frame.leg, name, text: frame.gap ? "…" : String(frame.text || ""), gap: !!frame.gap, at: Date.now() });
            if (c.lines.length > 4) c.lines.splice(0, c.lines.length - 4);
        },

        // ==== The network (plans/archive/Comms-Messaging.md §8.3 items 8-15, phase 5; docs/interfaces/WebRTC.md "On a bad
        // network" and "The direct path"). Kept to these functions so the call screen's own work stays apart. ====

        // ---- audio: RED and DTX (item 8) ----
        // An end-to-end encrypted call leaves RED out of its offers and answers: the SFrame transform sees the RED payload
        // whole, which neither the media server nor the other page could take apart (in-band FEC, inside each Opus frame,
        // stays). A plain call offers it as the browser does, and the media server takes it.
        audioCodecs(tx, callSessionId) {
            if (!tx || !tx.setCodecPreferences || !call.keysOn(callSessionId)) return;
            const kind = (tx.receiver && tx.receiver.track && tx.receiver.track.kind) || (tx.sender && tx.sender.track && tx.sender.track.kind);
            const caps = root.RTCRtpReceiver && root.RTCRtpReceiver.getCapabilities ? root.RTCRtpReceiver.getCapabilities("audio") : null;
            if (kind !== "audio" || !caps) return;
            try {
                tx.setCodecPreferences(caps.codecs.filter((c) => String(c.mimeType).toLowerCase() !== "audio/red"));
            } catch (err) {
                console.warn("call: RED left in", err);
            }
        },
        // The other side's description with DTX asked of this page's Opus (usedtx=1): silence goes as a packet every
        // 400 ms instead of fifty a second, on a phone's mobile data too. The browser reads it from the description it is
        // given. Update each media section so BUNDLE sees the same parameters for the same codec.
        withDtx(sdp) {
            if (!sdp) return sdp;
            return sdp.split(/(?=^m=)/m).map((section) => {
                const opus = Array.from(section.matchAll(/^a=rtpmap:(\d+) opus\/48000(?:\/\d+)?$/gim), (map) => map[1]);
                if (!opus.length) return section;
                return section.replace(/^(a=fmtp:(\d+) )([^\r\n]*)/gm, (line, head, payload, params) =>
                    opus.includes(payload) && !/(^|;)\s*usedtx\s*=/i.test(params) ? head + params + ";usedtx=1" : line);
            }).join("");
        },

        // ---- a lost path: an ICE restart before a new join (items 10, 11) ----
        // disconnected: restart ICE after a moment unless it comes back; failed: restart, or join again when a restart
        // just now did not bring it back. The media server takes the page's offer with new ICE credentials.
        onConnectionState(pc) {
            if (pc !== call.pc) return;
            const s = pc.connectionState;
            if (s === "connected") {
                state.phase = "connected";
                call.restartedAt = 0;
            } else if (s === "disconnected") {
                state.phase = "reconnecting";
                setTimeout(() => { if (pc === call.pc && pc.connectionState === "disconnected") call.restartIce("disconnected"); }, 1500);
            } else if (s === "failed") {
                state.phase = "reconnecting";
                if (call.restartedAt && Date.now() - call.restartedAt < 10000) call.rejoin();
                else call.restartIce("failed");
            }
        },
        // A network change (the Android app's ConnectivityManager callback, the browser's online and connection change
        // events) or a path that stopped bringing media: new candidates on the same connection, no new ring, no new join.
        networkChanged() {
            if (state.current && call.pc) call.restartIce("network");
        },
        listenForNetworkChanges() {
            if (call.listening || !root.addEventListener) return;
            call.listening = true;
            root.addEventListener("online", () => call.networkChanged());
            const conn = root.navigator && root.navigator.connection;
            if (conn && conn.addEventListener) conn.addEventListener("change", () => call.networkChanged());
        },
        restartIce(reason) {
            const pc = call.pc;
            if (!pc || !state.current || pc.signalingState === "closed") return Promise.resolve(false);
            // one at a time, and not more than every 3 s
            if (call.restartedAt && Date.now() - call.restartedAt < 3000) return Promise.resolve(false);
            call.restartedAt = Date.now();
            if (pc.connectionState !== "connected") state.phase = "reconnecting";
            const started = pc;
            // a restart that does not reconnect within 8 s joins again (the media server took the old peer down, or the
            // socket was lost too)
            setTimeout(() => {
                if (started !== call.pc || !state.current || started.connectionState === "connected") return;
                if (call.direct) call.toRelay("restart");
                else call.rejoin();
            }, 8000);
            if (pc.restartIce) pc.restartIce();
            if (call.direct) return call.directOffer().then(() => true);
            call.chain = (call.chain || Promise.resolve()).then(() => {
                if (pc !== call.pc || pc.signalingState !== "stable") return null;
                call.pendingOffer = true;
                return pc.createOffer({ iceRestart: true }).then((offer) => pc.setLocalDescription(offer)).then(() =>
                    call.send({ rtc: "offer", callSessionId: state.current, callLegId: state.legId, sdp: pc.localDescription.sdp, id: call.nextId++ }));
            }).catch((err) => { call.pendingOffer = false; console.warn("call: ICE restart (" + reason + ") failed", err); });
            return call.chain.then(() => true);
        },

        // ---- the quality icon and the media watchdog (item 14) ----
        // Every 2 s from getStats: the loss of what comes in, the round trip and the audio jitter give the level; the
        // uplink is the cause ("Your network is weak") when the other side reports losing what this page sends, or the
        // browser holds its video down for bandwidth. Nothing coming in for 4 s on a connected path (a NAT that gave the
        // page a new port the other side does not know) restarts ICE.
        watch(pc) {
            call.unwatch();
            call.sampled = null;
            state.network = null;
            call.watchTimer = setInterval(() => call.sample(pc), 2000);
        },
        unwatch() {
            if (call.watchTimer) clearInterval(call.watchTimer);
            call.watchTimer = null;
        },
        sample(pc) {
            if (pc !== call.pc || !state.current) return call.unwatch();
            if (!pc.getStats) return null;
            return pc.getStats().then((stats) => {
                const now = { received: 0, lost: 0, jitter: 0, rtt: null, upLoss: 0, limited: false, outgoing: null };
                stats.forEach((s) => {
                    if (s.type === "inbound-rtp") {
                        now.received += s.packetsReceived || 0;
                        now.lost += Math.max(0, s.packetsLost || 0);
                        if (s.kind === "audio") now.jitter = Math.max(now.jitter, s.jitter || 0);
                    } else if (s.type === "remote-inbound-rtp") {
                        now.upLoss = Math.max(now.upLoss, s.fractionLost || 0);
                        if (s.roundTripTime != null) now.rtt = Math.max(now.rtt || 0, s.roundTripTime);
                    } else if (s.type === "outbound-rtp" && s.kind === "video" && s.qualityLimitationReason === "bandwidth") {
                        now.limited = true;
                    } else if (s.type === "candidate-pair" && s.nominated && s.state === "succeeded") {
                        if (s.currentRoundTripTime != null) now.rtt = Math.max(now.rtt || 0, s.currentRoundTripTime);
                        if (s.availableOutgoingBitrate != null) now.outgoing = s.availableOutgoingBitrate;
                    }
                });
                const was = call.sampled;
                call.sampled = Object.assign(now, { at: Date.now(), stalled: was ? was.stalled : 0 });
                if (!was) return;
                const got = now.received - was.received;
                const lost = Math.max(0, now.lost - was.lost);
                const loss = got + lost > 0 ? lost / (got + lost) : 0;
                const rtt = now.rtt || 0;
                const weak = now.upLoss > 0.05 || (now.limited && now.outgoing != null && now.outgoing < 200000);
                const level = loss > 0.1 || rtt > 0.6 || now.jitter > 0.1 || weak ? "poor" : loss > 0.03 || rtt > 0.3 || now.jitter > 0.05 ? "fair" : "good";
                const changed = state.network?.level !== level;
                state.network = { level, loss, rtt, jitter: now.jitter, weak };
                if (changed) call.chooseLayers();
                const expecting = Object.keys(state.remotes).some((leg) => (call.tracks[leg] || []).length);
                now.stalled = pc.connectionState === "connected" && expecting && got === 0 ? (was.stalled || 0) + 1 : 0;
                // at most every 20 s: the other side's own outage stalls this page too, and its restart cannot help
                if (now.stalled >= 2 && !(call.stallRestartAt && Date.now() - call.stallRestartAt < 20000)) {
                    now.stalled = 0;
                    call.stallRestartAt = Date.now();
                    call.restartIce("stalled");
                }
            }, () => null);
        },

        // ---- the direct path (item 15) ----
        // A one-to-one call of two users of this server whose view says direct (neither keeps their calls on the media
        // server, no guest or phone in it): the page's media goes to the other page peer to peer, and its socket carries
        // only their signaling ({rtc: 'peer', to, kind}) through the call's media node. Each page says hello as it
        // joins; the page with the lower leg id offers. The STUN of the call's TURN servers gives each page its public
        // address (the TURN servers relay only to media servers). When the two do not connect within DIRECT_WAIT_MS,
        // or a third person, a recording, captions or a screen share comes, the call moves to the media server (toRelay)
        // and the other page follows. An encrypted call stays encrypted on either path: the same SFrame transforms and
        // keys (moqui.callKeys), each track decrypted with the keys of the other leg.
        useDirect(callSessionId) {
            const view = state.calls[callSessionId];
            return !!(view && view.direct && !call.guest && !call.presenterTab && root.RTCPeerConnection && !(call.relayOnly || {})[callSessionId]);
        },
        otherLeg(view) {
            const legs = ((view && view.participants) || []).filter((p) => p.userId !== call.me).flatMap((p) => p.legs || []);
            const leg = legs.find((l) => l.status === "answered" && l.type === "web");
            return leg ? leg.callLegId : null;
        },
        // the STUN of the call's TURN servers: UDP only, no credential
        stunOnly(iceServers) {
            const urls = [];
            for (const server of iceServers || []) {
                for (const url of [].concat(server.urls || server.url || [])) {
                    const m = /^turn:([^?]+)(\?.*)?$/i.exec(String(url));
                    if (m && !/transport=tcp/i.test(m[2] || "")) urls.push("stun:" + m[1]);
                    else if (/^stun:/i.test(String(url))) urls.push(String(url));
                }
            }
            return urls.length ? [{ urls: Array.from(new Set(urls)) }] : [];
        },
        connectDirect(stream, iceServers) {
            const id = state.current;
            const legId = state.legId;
            if (!id) return Promise.resolve();
            // W8: as connectWith, no media of an encrypted call without its keys
            const known = state.calls[id];
            if (known && known.e2ee && !call.keysOn(id)) return call.connectWith(stream, iceServers);
            if (call.unsubscribe) call.unsubscribe();
            const client = call.vm && call.vm.notificationClient;
            call.unsubscribe = client ? client.registerListener("rtc:" + id, call.onFrame) : null;
            if (call.pc) {
                try { call.pc.close(); } catch (e) { /* closed */ }
            }
            call.endDirect();
            call.directPc(id, stream, iceServers);
            call.joinId = call.nextId++;
            call.send({ rtc: "join", direct: true, callSessionId: id, callLegId: legId, id: call.joinId });
            return Promise.resolve();
        },
        // The direct path's connection to the other page (call.direct, call.pc): this page's tracks to send, and the
        // handlers of its candidates, negotiation and state. Its peer is the other page's leg, once it is heard from.
        directPc(id, stream, iceServers) {
            const pc = new root.RTCPeerConnection({ bundlePolicy: "max-bundle", iceServers: call.stunOnly(iceServers) });
            call.pc = pc;
            call.chain = Promise.resolve();
            call.sentLayers = {};
            call.screenTx = null;
            call.pendingOffer = false;
            state.sharing = false;
            state.path = "direct";
            call.direct = { pc, peer: null, polite: false, making: false, ignoreOffer: false, started: false, timer: null, candidates: [], iceServers };
            const audio = stream && stream.getAudioTracks()[0];
            const camera = stream && stream.getVideoTracks()[0];
            // What each page sends goes on transceivers of its own, send only, and what it receives on the ones the other's
            // offer makes, as on the media server's path: Chrome's receive transform (SFrame) sees no frames on a
            // transceiver that also sends with one. So the answering page sends after its own offer, a second round the
            // first answer starts (negotiationneeded).
            const audioTx = audio ? pc.addTransceiver(audio, { direction: "sendonly", streams: [stream] }) : null;
            const videoTx = camera ? pc.addTransceiver(camera, { direction: "sendonly", streams: [stream] }) : null;
            call.cameraTx = videoTx;
            const emptyTx = audio || camera ? null : pc.addTransceiver("audio", { direction: "recvonly" });
            call.audioCodecs(audioTx || emptyTx, id);
            if (call.keysOn(id)) {
                if (audio) moqui.callKeys.attachSender(audioTx.sender, "audio");
                if (camera) moqui.callKeys.attachSender(videoTx.sender, "video");
            }
            pc.ontrack = (event) => call.onDirectTrack(event);
            pc.onicecandidate = (event) => {
                if (!event.candidate || !event.candidate.candidate) return;
                const frame = { kind: "candidate", candidate: event.candidate.candidate, sdpMid: event.candidate.sdpMid, sdpMLineIndex: event.candidate.sdpMLineIndex };
                if (call.direct && call.direct.pc === pc && call.direct.peer) call.sendPeer(frame);
                else if (call.direct && call.direct.pc === pc) call.direct.candidates.push(frame);
            };
            pc.onnegotiationneeded = () => {
                const d = call.direct;
                if (d && d.pc === pc && d.peer && d.started && pc.signalingState === "stable" && !d.making) call.directOffer();
            };
            pc.onconnectionstatechange = () => {
                const d = call.direct;
                if (!d || d.pc !== pc) return;
                if (pc.connectionState === "connected") {
                    state.phase = "connected";
                    call.restartedAt = 0;
                    if (d.timer) { clearTimeout(d.timer); d.timer = null; }
                    if (!d.told) { d.told = true; call.sendPeer({ kind: "connected" }); }
                } else if (pc.connectionState === "disconnected") {
                    state.phase = "reconnecting";
                    setTimeout(() => { if (call.direct === d && pc.connectionState === "disconnected") call.restartIce("disconnected"); }, 1500);
                } else if (pc.connectionState === "failed") {
                    // once restarted, a direct path that fails again goes to the media server
                    if (call.restartedAt && Date.now() - call.restartedAt < 10000) call.toRelay("failed");
                    else call.restartIce("failed");
                }
            };
            call.watch(pc);
            return pc;
        },
        // The direct path's wait: armed once the other page is in the call (it answered, or said hello), so a page whose
        // other has gone to the media server (an older page, another device, a reload there) does not wait for ever.
        armDirectWait() {
            const d = call.direct;
            if (!d || d.timer) return;
            d.timer = setTimeout(() => { if (call.direct === d && d.pc.connectionState !== "connected") call.toRelay("timeout"); }, DIRECT_WAIT_MS);
        },
        sendPeer(frame) {
            const d = call.direct;
            if (!d || !d.peer || !state.current) return;
            call.send(Object.assign({ rtc: "peer", callSessionId: state.current, callLegId: state.legId, to: d.peer }, frame));
        },
        hello(to) {
            if (!to || !state.current) return;
            call.send({ rtc: "peer", kind: "hello", callSessionId: state.current, callLegId: state.legId, to });
            call.armDirectWait();
        },
        onDirectJoined(frame) {
            const d = call.direct;
            if (!d) return null;
            d.joined = true;
            const other = call.otherLeg(state.calls[state.current]);
            d.helloTo = other;
            call.hello(other);
            return null;
        },
        // the call's new view: the other page answered (hello to it), or the call left the direct path (to the media server)
        directViewChanged(view) {
            const d = call.direct;
            if (!d) return;
            if (!view.direct || view.status === "ended") {
                if (view.status !== "ended") call.toRelay("view");
                return;
            }
            // a move of the other person's: the first connection goes once its leg left (finishMove), and a new leg's hello
            // that came before the view named it as a move is taken now
            const old = call.directOld;
            if (old && old.peer && !call.legAnswered(view, old.peer)) call.closeDirectOld();
            if (d.movingHello && d.peer && call.movesFrom(view, d.movingHello) === d.peer) {
                const from = d.movingHello;
                d.movingHello = null;
                call.onPeer({ kind: "hello", from, callLegId: state.legId });
                return;
            }
            const other = call.otherLeg(view);
            if (d.joined && !d.peer && other && other !== d.helloTo) {
                d.helloTo = other;
                call.hello(other);
            }
        },
        // the leg a leg of the call moves from (move#Call), by the call's view
        movesFrom(view, legId) {
            const leg = ((view && view.participants) || []).flatMap((p) => p.legs || []).find((l) => l.callLegId === legId);
            return (leg && leg.status === "answered" && leg.movedFromLegId) || null;
        },
        legAnswered(view, legId) {
            return ((view && view.participants) || []).flatMap((p) => p.legs || []).some((l) => l.callLegId === legId && l.status === "answered");
        },
        // The other person moves the call to another device of theirs on the direct path (move#Call; plans/archive/Comms-Messaging2.md
        // §1): this page makes a second connection, to the new leg, while the first goes on (directOld), so neither side
        // hears a gap. The new leg's media connected, the server closes the old leg (finishMove) and the first connection
        // goes (directViewChanged). When the two do not connect (DIRECT_WAIT_MS, a failure), the call goes to the media
        // server as on any direct call (toRelay).
        directMoveTo(legId) {
            const old = call.direct;
            if (!old || !state.current) return;
            if (old.timer) { clearTimeout(old.timer); old.timer = null; }
            call.closeDirectOld();
            call.directOld = old;
            call.directPc(state.current, state.localStream, old.iceServers);
            call.direct.joined = true;
            call.direct.helloTo = legId;
        },
        // the first connection of a move: closed, and its leg's tiles gone (a closed connection's tracks end with no event)
        closeDirectOld() {
            const old = call.directOld;
            call.directOld = null;
            if (!old) return;
            try { old.pc.close(); } catch (e) { /* closed */ }
            if (old.peer && !(call.direct && call.direct.peer === old.peer)) {
                delete state.remotes[old.peer];
                delete call.tracks[old.peer];
            }
        },
        // the first page to hear from the other takes it as its peer; a different leg (the other's other tab) is ignored
        knowPeer(from) {
            const d = call.direct;
            if (d.peer) return d.peer === from;
            d.peer = from;
            d.polite = String(state.legId) > String(from);
            d.candidates.splice(0).forEach((c) => call.sendPeer(c));
            call.armDirectWait();
            return true;
        },
        // the first offer, once: the lower leg id makes it on hello or on ready, whichever comes first
        firstOffer() {
            const d = call.direct;
            if (!d || d.polite || d.started || d.making || d.pc.signalingState !== "stable") return null;
            return call.directOffer();
        },
        onPeer(frame) {
            let d = call.direct;
            if (!d || !frame.from || frame.callLegId !== state.legId) return null;
            // the other person's new leg, moving the call to another device of theirs (move#Call), says hello: this page
            // connects to it too (directMoveTo). Before the call's view names it as a move, it waits for that view.
            if (frame.kind === "hello" && d.peer && frame.from !== d.peer) {
                if (call.movesFrom(state.calls[state.current], frame.from) !== d.peer) { d.movingHello = frame.from; return null; }
                call.directMoveTo(frame.from);
                d = call.direct;
            }
            const pc = d.pc;
            switch (frame.kind) {
                case "hello":
                    if (!call.knowPeer(frame.from)) return null;
                    call.sendPeer({ kind: "ready" });
                    return call.firstOffer();
                case "ready":
                    if (!call.knowPeer(frame.from)) return null;
                    return call.firstOffer();
                case "offer": {
                    if (!call.knowPeer(frame.from)) return null;
                    const collision = d.making || pc.signalingState !== "stable";
                    d.ignoreOffer = !d.polite && collision;
                    if (d.ignoreOffer) return null;
                    d.started = true;
                    return pc.setRemoteDescription({ type: "offer", sdp: call.withDtx(frame.sdp) })
                        .then(() => pc.getTransceivers().forEach((tx) => call.audioCodecs(tx, state.current)))
                        .then(() => pc.setLocalDescription())
                        .then(() => call.sendPeer({ kind: "answer", sdp: pc.localDescription.sdp }));
                }
                case "answer":
                    if (frame.from !== d.peer || pc.signalingState !== "have-local-offer") return null;
                    return pc.setRemoteDescription({ type: "answer", sdp: call.withDtx(frame.sdp) }).catch((err) => console.warn("call: direct answer", err));
                case "candidate":
                    if (frame.from !== d.peer) return null;
                    return pc.addIceCandidate({ candidate: frame.candidate, sdpMid: frame.sdpMid, sdpMLineIndex: frame.sdpMLineIndex })
                        .catch((err) => { if (!d.ignoreOffer) console.warn("call: direct candidate", err); });
                case "relay":
                    // from the other page, or from the media node for it (its page is on the media server already)
                    if (!d.peer || frame.from === d.peer) call.toRelay("peer");
                    return null;
                default:
                    return null;
            }
        },
        // this page's offer to the other page (the first, a track added or stopped, an ICE restart)
        directOffer() {
            const d = call.direct;
            if (!d || !d.peer) return Promise.resolve();
            const pc = d.pc;
            d.started = true;
            d.making = true;
            return pc.setLocalDescription()
                .then(() => call.sendPeer({ kind: "offer", sdp: pc.localDescription.sdp }))
                .catch((err) => console.warn("call: direct offer", err))
                .then(() => { d.making = false; });
        },
        onDirectTrack(event) {
            const d = call.direct;
            if (!d || !d.peer || !event.track) return;
            const legId = d.peer;
            if (call.keysOn(state.current) && event.receiver) moqui.callKeys.attachReceiver(event.receiver, event.track.kind, legId);
            call.remote(legId);
            const list = call.tracks[legId];
            if (!list.includes(event.track)) list.push(event.track);
            event.track.onended = () => call.dropTrack(legId, null, event.track);
            call.sortTracks(legId);
        },
        // The call goes to the media server, for good on this page: the other page is told, unless it told this one.
        toRelay(reason) {
            const d = call.direct;
            if (!d || !state.current) return Promise.resolve();
            call.relayOnly = call.relayOnly || {};
            call.relayOnly[state.current] = true;
            if (reason !== "peer") call.sendPeer({ kind: "relay" });
            call.endDirect();
            state.remotes = {};
            call.tracks = {};
            call.trackSources = {};
            state.phase = "joining";
            // a connect still fetching its ICE servers makes no pc after this one
            call.connectAttempt = (call.connectAttempt || 0) + 1;
            return call.connectWith(state.localStream, d.iceServers).catch((err) => (state.error = String((err && err.message) || err)));
        },
        endDirect() {
            call.closeDirectOld();
            const d = call.direct;
            if (!d) return;
            if (d.timer) clearTimeout(d.timer);
            call.direct = null;
        },

        saveSettings(changes) {
            const pushToTalk = call.pushToTalk();
            Object.assign(state.settings, changes || {});
            writeSettings(state.settings);
            if (state.current && call.pushToTalk() !== pushToTalk) call.pushToTalkChanged();
        }
    };
    moqui.call = call;
    call.paths = call.keptPaths();
    // push-to-talk's Space, before the page's own keys see it; a window left with the key down lets it go
    if (root.addEventListener) {
        root.addEventListener("keydown", (event) => call.talkKey(event), true);
        root.addEventListener("keyup", (event) => call.talkKey(event), true);
        root.addEventListener("blur", () => call.talkUp());
        // the call's side panel is chosen when it opens (wide()); a window made narrow under it (the desktop app's side
        // column beside a web tab, plans/archive/Autofill-Tools.md §3.3) closes the panel, and the call goes on in its
        // floating window
        root.addEventListener("resize", () => call.narrowed());
    }

    // ---- components (registered by WebrootVue.qvt.js) ----
    const components = (moqui.qvtComponents = moqui.qvtComponents || {});

    components["m-call-presentation"] = {
        name:"mCallPresentation",
        // folded: what it takes to present is behind one button, where there is little room
        props:{view:Object,folded:Boolean},
        data() { return {call:state,motion:false,scale:1,x:0,y:0,forward:false,notice:"",
            annotating:false,inkTool:"draw",inkColor:"#e53935",inkPin:false,
            picker:false,boardList:[],boardCanCreate:false,boardName:"",selectedBoard:"",boardBusy:false,followBoard:true}; },
        computed:{
            owner() { return this.call.stage.callLegId; },
            mine() { return !!this.owner && (this.owner === this.call.legId || this.owner === this.call.screenLegId); },
            pending() { return this.call.stage.requests || []; },
            asking() { return this.pending.includes(this.call.legId) || (!!this.call.screenLegId && this.pending.includes(this.call.screenLegId)); },
            native() { return call.nativeShareSupported(); },
            sealable() { return call.nativeSealSupported(); },
            host() { return !!this.view?.participants?.some(p => p.userId && p.userId === call.me && p.role === "host"); },
            sharing() { return call.shareKind(this.call.stage.kind); },
            // the Assist presenter's browser on the stage (plans/archive/Assist-Presenter.md §2.4, §2.10)
            browserStage() { return this.call.stage.kind === "browser"; },
            presenterNotice() { return this.browserStage ? this.call.presenter : null; },
            presenterBanner() {
                const n = this.presenterNotice;
                if (!n) return t("Assist presenter");
                return [t("Assist presenter"), n.account ? t("signed in as {account}").replace("{account}", n.account) : "",
                    n.externalWeb ? t("external sites on") : t("internal only")].filter((part) => part).join(" · ");
            },
            presenterPaused() { return !!this.presenterNotice && this.presenterNotice.state === "paused"; },
            // a guest is offered the presenter's track but sent no media until the host lets guests watch (§2.10)
            guestHidden() { return this.guest && this.browserStage && !(this.presenterNotice && this.presenterNotice.guestsView); },
            inkAllowed() {return this.mine || this.call.stage.inkMode==="everyone" || (this.call.stage.inkMode==="hosts" && this.host);},
            boardId() { return this.call.stage.kind === "board" ? this.call.stage.wikiPageId : null; },
            guest() { return call.guest; },
            followStage(){return this.call.stage.kind==="follow";},
            eligible(){return !call.guest && !!call.followPath(this.$root.currentLinkUrl || root.location.href);},
            stream() { return this.mine ? (this.call.sharing && call.screenStream) : (this.owner && this.call.remotes[this.owner]?.screen); },
            supported() { return !!root.navigator?.mediaDevices?.getDisplayMedia || call.nativeShareSupported(); },
            tabControls() { return this.mine && this.call.capture?.surface === "tab" && !!call.captureController?.forwardWheel; },
            modes() { return [{value:"CsmAnyone",label:t("Anyone")},{value:"CsmHosts",label:t("Hosts only")},{value:"CsmAsk",label:t("Ask a host")}]; },
            presenter() {
                if (this.browserStage) return t("{name} is presenting a browser").replace("{name}", (this.call.presenter && this.call.presenter.agentName) || call.nameOf(this.owner));
                return this.mine ? t("You are presenting") : t("{name} is presenting").replace("{name}",call.nameOf(this.owner));
            },
            boardPresenter() { return this.mine ? t("You are presenting a board") : t("{name} is presenting a board").replace("{name}",call.nameOf(this.owner)); },
            landscape() { return this.call.phoneLandscape && !this.mine; }
        },
        watch:{owner() { this.fit(); this.forward=false; this.notice=""; this.followBoard=true; }, boardId(){this.followBoard=true;}},
        methods:{
            t, name:call.nameOf, command:call.stageCommand, ask:call.requestPresentation, capture:call.shareScreen, stop:call.stopShare,
            shareNative:call.shareNative,
            setLook:call.setLook,
            setFollowing:call.setFollowing,
            openPresenterPage:call.openPresenterPage,
            drawInk:call.drawInk,
            async snapshot(){try{await call.snapshotBoard(this.$refs.viewport?.querySelector("video"));}catch(e){this.notice=String(e.message || e);}},
            async boardPicker() {
                const id=this.call.current;
                try {
                    const result=await call.request("meetingBoards",{callSessionId:id},"GET");
                    if (this.call.current!==id || result.errors) return;
                    this.boardList=result.boards || []; this.boardCanCreate=!!result.canCreate;
                    this.selectedBoard="";this.boardName="";this.picker=true;
                } catch (err) {this.notice=String(err.message || err);}
            },
            async showBoard(create) {
                let id=this.selectedBoard.trim();
                if (this.boardBusy || (create ? !this.boardName.trim() : !id)) return;
                this.boardBusy=true;
                try {
                    if (this.view?.e2ee && !this.boardList.length && !await moqui.confirmAction(t("Not end-to-end encrypted: the server stores this board. Continue?"))) return;
                    if (create) {
                        const reply=await call.request("createMeetingBoard",{callSessionId:this.call.current,pageName:this.boardName.trim()});
                        if (!reply.wikiPageId || reply.errors) return;
                        id=reply.wikiPageId;
                    }
                    this.picker=false;
                    await call.requestPresentation("board",id);
                } catch(err) {this.notice=String(err.message || err);}
                finally {this.boardBusy=false;}
            },
            drawing(key, enabled) {
                call.request("boardDrawing",{callSessionId:this.call.current,wikiPageId:this.boardId,
                    memberCanEdit:key==="memberCanEdit"?enabled:this.call.stage.memberCanEdit!==false,
                    guestCanEdit:key==="guestCanEdit"?enabled:this.call.stage.guestCanEdit!==false});
            },
            boardFileUrl() {
                return call.base().replace(/Calls$/, "Boards/Board/image")+"?wikiPageId="+encodeURIComponent(this.boardId)+
                    "&callSessionId="+encodeURIComponent(this.call.current)+"&callLegId="+encodeURIComponent(this.call.legId)+"&filename={name}";
            },
            boardUploadUrl() {
                return call.base().replace(/Calls$/, "Boards/Board/uploadImage")+"?callSessionId="+
                    encodeURIComponent(this.call.current)+"&callLegId="+encodeURIComponent(this.call.legId);
            },
            boardClient() {
                const source=call.guest || call.vm?.notificationClient;
                if (!source) return null;
                if (!call.guest) return source;
                return call.guest;
            },
            setMode(value) { call.request("setCallShareMode",{callSessionId:this.call.current,shareModeEnumId:value}); },
            fit() { this.scale=1;this.x=0;this.y=0; },
            actual() {
                const video=this.$refs.viewport?.querySelector("video");
                if (!video?.videoWidth) return;
                this.x=this.y=0;
                this.scale=Math.max(video.videoWidth/video.clientWidth,video.videoHeight/video.clientHeight);
            },
            zoom(scale) { this.scale=Math.max(0.5,Math.min(8,scale)); },
            wheel(event) {
                if (this.mine || this.forward) return;
                event.preventDefault();
                this.zoom(this.scale*Math.exp(-event.deltaY/350));
            },
            pointer(event, kind) {
                if (this.mine || (this.annotating && this.inkAllowed)) return;
                if (!this.pointers) this.pointers=new Map();
                const id=event.pointerId, prev=this.pointers.get(id);
                if (kind === "end") {this.pointers.delete(id);return;}
                if (kind === "start") event.currentTarget.setPointerCapture(id);
                if (kind === "move" && !prev) return;
                const next={x:event.clientX,y:event.clientY};
                this.pointers.set(id,next);
                if (kind !== "move") return;
                const other=[...this.pointers].find(([key])=>key!==id)?.[1];
                if (other) {
                    const distance=Math.hypot(prev.x-other.x,prev.y-other.y);
                    if(distance>1)this.zoom(this.scale*Math.hypot(next.x-other.x,next.y-other.y)/distance);
                } else {this.x+=next.x-prev.x;this.y+=next.y-prev.y;}
            },
            async control(method) {
                try {
                    const ctrl=call.captureController;
                    if(method === "forwardWheel") {
                        await ctrl.forwardWheel(this.forward?null:this.$refs.viewport.querySelector("video"));
                        this.forward=!this.forward;
                    } else await ctrl[method]();
                } catch(err) {this.notice=String(err.message || err);}
            },
            fullscreen() { this.$refs.viewport?.requestFullscreen?.().catch(err=>{this.notice=String(err.message || err);}); }
        },
        template:`<section class="m-call-presentation q-mb-xs">
            <div class="row items-center q-gutter-xs">
                <span v-if="sharing && (!mine || call.sharing)" role="status" class="text-subtitle2">{{presenter}}</span>
                <q-btn v-if="sharing && !browserStage && (host || mine)" flat dense color="negative" :label="mine && !call.sharing ? t('Cancel') : t('Stop sharing')" @click="mine ? stop() : command('stop',{previousLegId:owner})"/>
                <q-btn v-if="browserStage && host" flat dense color="negative" :label="t('Stop presentation')" @click="command('stop',{previousLegId:owner})"/>
                <q-btn v-if="browserStage && call.presenterPage && !guest" flat dense icon="sym_o_open_in_new" :label="t('Open in my view')" @click="openPresenterPage"/>
                <component :is="folded ? 'q-btn-dropdown' : 'div'" class="m-call-present" :class="{'row items-center q-gutter-xs':!folded}" v-bind="folded ? {flat:true,dense:true,noCaps:true,icon:'sym_o_present_to_all',label:t('Present')} : {}">
                <div :class="folded ? 'column items-start q-pa-xs' : 'contents'">
                <q-btn v-if="eligible && !(mine && followStage)" flat dense icon="sym_o_present_to_all" :disable="!host && call.shareMode==='CsmHosts'" :label="t('Present this screen')" @click="ask('follow')"/>
                <q-btn v-if="!guest" flat dense icon="sym_o_draw" :disable="!host && call.shareMode==='CsmHosts'" :label="t('Whiteboard')" @click="boardPicker"/>
                <q-btn v-if="supported && (!mine || (boardId && !call.sharing)) && !asking" flat dense icon="sym_o_present_to_all" :disable="(!host && call.shareMode === 'CsmHosts') || (native && !!view?.e2ee && !sealable) || call.picking" :title="native && view?.e2ee && !sealable ? t('Sharing the phone screen in an end-to-end encrypted call needs a newer app') : undefined" :label="t('Share the screen')" @click="native ? shareNative() : ask()"/>
                <q-btn v-if="asking" flat dense :label="t('Cancel presentation request')" @click="call.screenLegId ? stop() : command('lower')"/>
                <q-btn-dropdown v-if="host" flat dense :label="t('Who can present')"><q-list dense>
                    <q-item v-for="mode in modes" :key="mode.value" clickable v-close-popup :active="call.shareMode===mode.value" @click="setMode(mode.value)">
                        <q-item-section>{{mode.label}}</q-item-section></q-item></q-list></q-btn-dropdown>
                </div></component>
            </div>
            <div v-if="followStage" class="m-screen-follow row items-center q-gutter-xs">
                <span role="status">{{call.followDenied ? t('{name} is on a screen you cannot open').replace('{name}',name(owner)) : presenter}}</span>
                <q-btn v-if="host || mine" dense flat :label="t('End screen presentation')" @click="command('stop',{previousLegId:owner})"/>
                <q-btn v-if="!guest && !mine" dense flat :label="call.following?t('Stop following'):t('Follow again')" @click="setFollowing(!call.following)"/>
                <q-btn v-if="mine && supported && !call.sharing" dense flat :disable="call.picking" :label="t('Share this tab with guests')" @click="capture('tab',false)"/>
                <q-btn v-if="mine && call.sharing" dense flat :label="t('Stop guest video')" @click="stop(false)"/>
                <m-call-video v-if="guest && stream" :stream="stream" muted class="full-width" style="max-height:52dvh;object-fit:contain"/>
                <span v-else-if="guest">{{t('Waiting for the presenter to share this tab')}}</span>
            </div>
            <div v-if="boardId" class="m-meeting-board">
                <div class="row items-center q-gutter-xs">
                    <span role="status" class="text-subtitle2">{{boardPresenter}}</span>
                    <q-btn v-if="!mine" dense flat :label="followBoard?t('Stop following'):t('Follow again')" @click="followBoard=!followBoard"/>
                    <q-btn v-if="mine && call.sharing" dense flat :label="t('Switch to screen')" @click="ask('screen')"/>
                    <q-btn v-if="mine || host" dense flat :label="t('Close board')" @click="command('stop',{previousLegId:owner})"/>
                    <q-btn-dropdown v-if="host" dense flat :label="t('Who can draw')"><q-list dense>
                        <q-item><q-toggle :label="t('Members')" :model-value="call.stage.memberCanEdit!==false" @update:model-value="v=>drawing('memberCanEdit',v)"/></q-item>
                        <q-item><q-toggle :label="t('Guests')" :model-value="call.stage.guestCanEdit!==false" @update:model-value="v=>drawing('guestCanEdit',v)"/></q-item>
                    </q-list></q-btn-dropdown>
                </div>
                <p v-if="view && view.e2ee" class="text-caption">{{t('Not end-to-end encrypted: the server stores this board')}}</p>
                <m-whiteboard :key="boardId" ref="stageBoard" stage :wiki-page-id="boardId" :leg-id="call.legId" :meeting-id="call.current"
                    :read-only="guest ? call.stage.guestCanEdit===false : call.stage.memberCanEdit===false"
                    :socket-client="boardClient()" :guest-files="guest ? guest.files : null" :user-name="guest ? guest.name : undefined"
                    :files-url="boardFileUrl()" :upload-url="boardUploadUrl()" :follow="!mine && followBoard ? owner : undefined" @unfollow="followBoard=false"/>
            </div>
            <q-dialog v-model="picker"><q-card style="width:min(30rem,95vw)">
                <q-card-section><h2 class="text-h6 q-my-none">{{t('Meeting boards')}}</h2>
                    <p v-if="view && view.e2ee" class="text-caption">{{t('Not end-to-end encrypted: the server stores this board')}}</p>
                    <q-list dense><q-item v-for="b in boardList" :key="b.wikiPageId" clickable @click="selectedBoard=b.wikiPageId;showBoard(false)">
                        <q-item-section avatar><q-icon name="sym_o_draw"/></q-item-section><q-item-section>{{b.title}}</q-item-section></q-item></q-list>
                    <form class="row q-gutter-xs q-mt-sm" @submit.prevent="showBoard(false)">
                        <q-input dense outlined class="col" v-model="selectedBoard" :label="t('Existing board ID')"/>
                        <q-btn flat :label="t('Present board')" type="submit" :disable="!selectedBoard.trim() || boardBusy"/></form>
                    <form v-if="boardCanCreate" class="row q-gutter-xs q-mt-sm" @submit.prevent="showBoard(true)">
                        <q-input dense outlined class="col" v-model="boardName" :label="t('Board name')"/>
                        <q-btn color="primary" unelevated type="submit" :label="t('New board')" :disable="!boardName.trim() || boardBusy"/></form>
                </q-card-section><q-card-actions align="right"><q-btn flat v-close-popup :label="t('Close')"/></q-card-actions>
            </q-card></q-dialog>
            <div v-if="host" v-for="leg in pending" :key="leg" class="row items-center q-gutter-xs">
                <span>{{t('{name} wants to present').replace('{name}',name(leg))}}</span><q-btn flat dense :label="t('Allow')" @click="command('approve',{targetLegId:leg})"/>
                <q-btn flat dense :label="t('Decline')" @click="command('lower',{targetLegId:leg})"/></div>
            <p v-if="sharing && mine && call.capture?.surface === 'phone'" class="text-caption">{{t('Your phone screen is shared. Stop sharing here or from the notification.')}}</p>
            <div v-if="sharing && mine && !call.sharing && !native" class="row items-center q-gutter-xs">
                <q-toggle v-model="motion" :label="motion?t('Optimize for video'):t('Optimize for text')"/>
                <q-btn unelevated color="primary" :disable="call.picking" :label="t('This tab')" @click="capture('tab',motion)"/>
                <q-btn outline :disable="call.picking" :label="t('A window or screen')" @click="capture('window',motion)"/>
            </div>
            <div v-if="sharing && call.stage.assistLook && call.captions.assist" class="m-call-look-switch q-py-xs">
                <template v-if="mine">
                    <q-toggle dense :model-value="call.stage.assistLook==='on' && !call.lookOff" :label="t('Assist may look at what I share when someone asks it')" @update:model-value="setLook"/>
                    <p class="text-caption q-mb-none">{{t('It gets one picture each time, as your screen is then, and everyone in the call is told. Mind what you show: in a window of this app too, the picture has the parts that Assist is otherwise kept from.')}}</p>
                </template>
                <span v-else class="text-caption"><q-icon :name="call.stage.assistLook==='on'?'sym_o_visibility':'sym_o_visibility_off'" class="q-mr-xs"/>{{call.stage.assistLook==='on' ? t('Assist may look at this screen when someone asks it') : t('Assist does not look at this screen')}}</span>
            </div>
            <div v-if="browserStage" role="status" class="m-call-presenter-banner row items-center q-gutter-xs text-caption">
                <q-icon name="sym_o_smart_toy"/><span>{{presenterBanner}}</span>
                <q-chip v-if="presenterPaused" dense square color="warning" text-color="black">{{t('Paused')}}</q-chip></div>
            <p v-if="guestHidden" class="text-caption">{{t('The host has not shared the presenter with guests')}}</p>
            <div v-if="sharing && stream" class="row items-center q-gutter-xs m-stage-ink-tools">
                <q-btn-dropdown v-if="mine || host" dense flat :label="t('Annotation permissions')"><q-list dense>
                    <q-item v-for="mode in ['off','hosts','everyone']" :key="mode" clickable v-close-popup :active="(call.stage.inkMode || 'off')===mode" @click="command('inkMode',{mode})">
                        <q-item-section>{{t({off:'Off',hosts:'Hosts',everyone:'Everyone'}[mode])}}</q-item-section></q-item>
                </q-list></q-btn-dropdown>
                <q-btn v-if="inkAllowed" dense flat icon="sym_o_edit" :label="annotating?t('Finish drawing'):t('Annotate')" @click="annotating=!annotating"/>
                <template v-if="inkAllowed && annotating">
                    <select v-model="inkTool" :aria-label="t('Drawing tool')"><option v-for="tool in ['draw','line','rectangle','ellipse','laser']" :key="tool" :value="tool">{{t(tool)}}</option></select>
                    <input type="color" v-model="inkColor" :aria-label="t('Ink color')"/>
                    <q-toggle dense v-model="inkPin" :label="t('Pin new strokes')"/>
                    <q-btn dense flat :disable="!call.inkStrokes.some(s=>!s.pinned && s.kind!=='laser')" :label="t('Pin last stroke')" @click="drawInk('pin',{strokeId:call.inkStrokes.filter(s=>!s.pinned && s.kind!=='laser').at(-1).id})"/>
                </template>
                <q-btn v-if="mine || host" dense flat :disable="!call.inkStrokes.length" :label="t('Clear ink')" @click="drawInk('clear')"/>
                <q-btn v-if="!guest" dense flat icon="sym_o_camera_alt" :label="t('Snapshot to board')" @click="snapshot"/>
            </div>
            <div v-if="sharing && stream && !guestHidden" ref="viewport" class="m-present-viewport relative-position" :class="{'m-present-preview':mine}"
                :style="{height:mine?'8rem':landscape?'calc(100dvh - 3rem)':'min(58dvh,48rem)',maxWidth:mine?'15rem':'100%',background:'#121212',borderRadius:'8px',overflow:'hidden',touchAction:'none'}"
                @wheel="wheel" @pointerdown="pointer($event,'start')" @pointermove="pointer($event,'move')" @pointerup="pointer($event,'end')" @pointercancel="pointer($event,'end')">
                <div class="relative-position" :style="{width:'100%',height:'100%',transform:'translate('+x+'px,'+y+'px) scale('+scale+')'}">
                    <m-call-video :stream="stream" muted style="width:100%;height:100%;object-fit:contain"/>
                    <m-ink-layer :active="inkAllowed && annotating" :strokes="call.inkStrokes" :hidden-echo="call.stage.inkEmbedded" :tool="inkTool" :color="inkColor" :pin="inkPin" @stroke="s=>drawInk('stroke',{stroke:s})"/>
                </div>
            </div>
            <div v-if="sharing && stream && !mine && !guestHidden" class="row items-center q-gutter-xs">
                <q-btn flat dense :label="t('Fit')" @click="fit"/><q-btn flat dense label="100%" @click="actual"/>
                <q-btn flat dense icon="sym_o_fullscreen" :aria-label="t('Full screen stage')" @click="fullscreen"/>
            </div>
            <div v-if="tabControls" class="row items-center q-gutter-xs">
                <q-btn flat dense :label="forward?t('Stop scrolling tab'):t('Scroll captured tab')" @click="control('forwardWheel')"/>
                <q-btn flat dense icon="sym_o_zoom_in" :aria-label="t('Zoom in captured tab')" @click="control('increaseZoomLevel')"/>
                <q-btn flat dense icon="sym_o_zoom_out" :aria-label="t('Zoom out captured tab')" @click="control('decreaseZoomLevel')"/>
            </div>
            <div v-if="notice" role="status" class="text-caption">{{notice}}</div>
        </section>`
    };

    // The Assist presenter of a call (plans/archive/Assist-Presenter.md §2.1, §2.6, §2.11): a host's dialog that starts one, and the
    // panel of a live one for the call's hosts and its directors (its queue, asks, directors, acts, Pause, Resume, Stop
    // presentation and End), and Ask the presenter for the rest of the signed-in members. The services are
    // org.moqui.agent.PresenterServices through the transitions of BasicComms Calls.xml.
    const PRESENTER_SIZES = ["390", "390-tall", "1024", "1024-tall", "1440", "1440-tall", "1920", "1920-tall", "2560", "3840"];
    const PRESENTER_REFUSALS = {
        presenterOff: "The Assist presenter is turned off on this server",
        notFound: "That presenter profile is not one you may use here",
        encrypted: "The presenter cannot join an end-to-end encrypted call",
        noRoom: "This call has no chat room for the presenter's requests",
        profile: "That presenter profile cannot be used: its account may do more than view",
        notYet: "External sites are not available to the presenter yet",
        busy: "No browser worker can take a presenter now",
        exists: "This call already has a presenter",
        failed: "The presenter's browser did not start"
    };
    // a size of the start dialog or the panel: a preset, or the custom width, height and scale (WIDTHxHEIGHTxSCALE)
    const presenterSizeOf = (choice, custom) => choice === "custom"
        ? `${Math.round(Number(custom.width) || 0)}x${Math.round(Number(custom.height) || 0)}x${custom.scale2 ? 2 : 1}` : choice;
    components["m-call-presenter"] = {
        name: "mCallPresenter",
        props: { view: Object },
        data() {
            return { call: state, profiles: [], agentId: null, size: "1440", guestsView: false, agentMayResize: false,
                busy: false, refusal: "", requestText: "", askText: "", directorId: null,
                // Custom in the size menus: its width and height in CSS pixels, and a device scale of 2
                custom: { width: 1600, height: 1000, scale2: false }, panelSize: null,
                // the panel's data (get#PresenterPanel), fetched on each notice: never in the notice every leg gets
                panelData: { queue: [], acts: [] } };
        },
        computed: {
            p() { return this.call.presenter; },
            me() { return moqui.call.me; },
            host() { return !!this.view && (this.view.participants || []).some((x) => x.userId && x.userId === this.me && x.role === "host"); },
            director() { return !!this.p && (this.p.directors || []).includes(this.me); },
            // the panel: the call's hosts and the users a host named (§2.6)
            panel() { return !!this.p && (this.host || this.director) && call.has("presenterPanel"); },
            // Ask the presenter: a signed-in member who does not direct it; guests and phones never direct or ask
            canAsk() { return !!this.p && !this.panel && !moqui.call.guest && this.p.state !== "ended" && call.has("requestPresenter"); },
            paused() { return !!this.p && this.p.state === "paused"; },
            queue() { return (this.panelData.queue || []).filter((r) => ["queued", "running"].includes(r.status)); },
            asks() { return (this.panelData.queue || []).filter((r) => r.status === "asked"); },
            acts() { return (this.panelData.acts || []).slice(-20); },
            directors() { return (this.p && this.p.directors) || []; },
            // the signed-in people in the call a host may name: not hosts, not agents or the presenter, not directors yet
            candidates() {
                return ((this.view && this.view.participants) || []).filter((x) => x.userId && x.identity === "local" && x.role !== "host" &&
                    !x.agent && !x.browser && !this.directors.includes(x.userId)).map((x) => ({ value: x.userId, label: x.displayName }));
            },
            onStage() { return this.call.stage.kind === "browser"; },
            sizeOptions() {
                return PRESENTER_SIZES.map((value) => ({ value, label: value.replace("-tall", " " + t("tall")) }))
                    .concat([{ value: "custom", label: t("Custom") }]);
            },
            // the stage is free again after another presenter, or a host's Stop: a host may take it back
            stageBack() { return this.paused && ["stageTaken", "stopped"].includes(this.p.pauseReason) && !!this.p.stageFree; },
            // a host raises the cap once, up to the profile's maximum (§2.11)
            canRaise() { return this.host && this.paused && this.p.pauseReason === "sessionCap" && !this.p.capRaised; },
            // the notice's revision while this person sees the panel
            panelRev() { return this.panel ? this.p.presenterSessionId + ":" + this.p.rev : null; },
            pauseText() {
                const why = this.p && this.p.pauseReason;
                if (this.stageBack) return t("The stage is free: present again?");
                return why === "sessionCap" ? t("Paused: the presenter reached its limit for this call")
                    : why === "failures" ? t("Paused: its last requests failed")
                    : why === "stageTaken" ? t("Paused: someone else is presenting")
                    : why === "stopped" ? t("Paused: a host stopped the presentation")
                    : why === "noHost" ? t("Paused: no host is in the call") : t("Paused");
            }
        },
        watch: {
            "call.presenterDialog"(open) { if (open) this.loadProfiles(); },
            panelRev: { handler() { this.loadPanel(); }, immediate: true }
        },
        methods: {
            t,
            nameOf(userId) {
                const found = ((this.view && this.view.participants) || []).find((x) => x.userId === userId);
                return found ? found.displayName : userId;
            },
            loadPanel() {
                if (!this.panelRev) { this.panelData = { queue: [], acts: [] }; return; }
                const rev = this.panelRev;
                moqui.call.request("presenterPanel", { callSessionId: this.call.current, presenterSessionId: this.p.presenterSessionId }, "GET", true)
                    .then((json) => { if (rev === this.panelRev && !json.reasonCode) this.panelData = { queue: json.queue || [], acts: json.acts || [] }; }, () => {});
            },
            loadProfiles() {
                this.refusal = "";
                moqui.call.request("presenterProfiles", { callSessionId: this.call.current }, "GET", true).then((json) => {
                    this.profiles = (json.profiles || []).map((x) => ({ value: x.agentId, label: x.agentName || x.agentId, caption: x.description || "" }));
                    if (!this.agentId && this.profiles.length) this.agentId = this.profiles[0].value;
                }, () => (this.profiles = []));
            },
            start() {
                if (!this.agentId || this.busy) return;
                this.busy = true;
                this.refusal = "";
                moqui.call.request("startPresenter", { callSessionId: this.call.current, agentId: this.agentId, size: presenterSizeOf(this.size, this.custom),
                    guestsView: this.guestsView, agentMayResize: this.agentMayResize }, "POST", true).then((json) => {
                    this.busy = false;
                    if (json.reasonCode) this.refusal = t(PRESENTER_REFUSALS[json.reasonCode] || "The presenter could not start");
                    else this.call.presenterDialog = false;
                }, (err) => { this.busy = false; this.refusal = String((err && err.message) || err); });
            },
            act(name, params) {
                return moqui.call.presenterRequest(name, params).then((json) => {
                    if (json.reasonCode && json.errors) this.refusal = json.errors;
                    return json;
                });
            },
            stopPresentation() { moqui.call.stageCommand("stop", { previousLegId: this.call.stage.callLegId }); },
            // the panel's size menu: a preset at once, Custom once its width and height are given
            changeSize(choice) {
                this.panelSize = choice;
                if (choice !== "custom") this.act("updatePresenter", { size: choice });
            },
            applyCustomSize() { this.act("updatePresenter", { size: presenterSizeOf("custom", this.custom) }); },
            setToggle(name, value) { this.act("updatePresenter", { [name]: value }); },
            end() {
                const text = t("End the Assist presenter? Its browser closes and its requests are dropped.");
                const ok = moqui.confirmAction ? moqui.confirmAction(text) : Promise.resolve(root.confirm(text));
                Promise.resolve(ok).then((yes) => { if (yes) this.act("endPresenter"); });
            },
            sendRequest() {
                const text = this.requestText.trim();
                if (!text) return;
                this.act("requestPresenter", { requestText: text }).then((json) => { if (!json.reasonCode) this.requestText = ""; });
            },
            sendAsk() {
                const text = this.askText.trim();
                if (!text) return;
                this.act("askPresenter", { requestText: text }).then((json) => { if (!json.reasonCode) this.askText = ""; });
            },
            grant() {
                if (!this.directorId) return;
                this.act("grantPresenterDirector", { userId: this.directorId }).then(() => (this.directorId = null));
            }
        },
        template:
            '<div class="m-call-presenter-host">' +
            // the start dialog (§2.1)
            '<q-dialog v-model="call.presenterDialog"><q-card style="width:min(30rem,95vw)" class="m-call-presenter-start">' +
            '<q-card-section><h2 class="text-h6 q-my-none">{{t(\'Add Assist presenter\')}}</h2>' +
            '<p class="text-caption">{{t(\'Assist shows a browser on the stage, signed in to an account that only reads, and works it on the requests of the hosts and the people they name.\')}}</p></q-card-section>' +
            '<q-card-section class="q-gutter-sm">' +
            '<q-select dense outlined emit-value map-options v-model="agentId" :options="profiles" :label="t(\'Presenter profile\')">' +
            '<template v-slot:no-option><q-item><q-item-section class="text-grey">{{t(\'No presenter profile you may use\')}}</q-item-section></q-item></template></q-select>' +
            '<q-select dense outlined emit-value map-options v-model="size" :options="sizeOptions" :label="t(\'Size\')"></q-select>' +
            '<div v-if="size === \'custom\'" class="row q-gutter-sm items-center"><q-input dense outlined type="number" class="col" v-model.number="custom.width" :label="t(\'Width\')"></q-input>' +
            '<q-input dense outlined type="number" class="col" v-model.number="custom.height" :label="t(\'Height\')"></q-input><q-toggle v-model="custom.scale2" :label="t(\'Scale 2\')"></q-toggle></div>' +
            '<q-toggle v-model="guestsView" :label="t(\'Guests may watch\')"></q-toggle>' +
            '<q-toggle v-model="agentMayResize" :label="t(\'Let the presenter change its size\')"></q-toggle>' +
            '<q-toggle :model-value="false" disable :label="t(\'External sites (not available yet)\')"></q-toggle>' +
            '<div v-if="refusal" role="alert" class="text-negative text-caption">{{refusal}}</div></q-card-section>' +
            '<q-card-actions align="right"><q-btn flat no-caps v-close-popup :label="t(\'Cancel\')"></q-btn>' +
            '<q-btn unelevated no-caps color="primary" :disable="!agentId || busy" :loading="busy" :label="t(\'Start\')" @click="start"></q-btn></q-card-actions>' +
            '</q-card></q-dialog>' +
            // the panel (§2.6, §2.11)
            '<q-card v-if="panel" flat bordered class="m-call-presenter-panel q-pa-sm q-mb-sm">' +
            '<div class="row items-center q-gutter-xs"><q-icon name="sym_o_smart_toy"></q-icon>' +
            '<span class="text-subtitle2">{{p.agentName || t(\'Assist presenter\')}}</span>' +
            '<span v-if="p.account" class="text-caption m-muted">· {{t(\'signed in as {account}\').replace(\'{account}\', p.account)}}</span>' +
            '<span class="text-caption m-muted">· {{p.size}} · {{p.externalWeb ? t(\'external sites on\') : t(\'internal only\')}}{{p.guestsView ? \' · \' + t(\'guests may watch\') : \'\'}}</span>' +
            '<q-chip v-if="paused" dense square color="warning" text-color="black">{{pauseText}}</q-chip><q-space></q-space>' +
            '<q-btn v-if="!paused" flat dense no-caps icon="sym_o_pause" :label="t(\'Pause\')" @click="act(\'pausePresenter\')"></q-btn>' +
            '<q-btn v-if="paused && host" flat dense no-caps icon="sym_o_play_arrow" :color="stageBack ? \'primary\' : undefined" :label="stageBack ? t(\'Present again\') : t(\'Resume\')" @click="act(\'resumePresenter\')"></q-btn>' +
            '<q-btn v-if="canRaise" flat dense no-caps icon="sym_o_trending_up" :label="t(\'Raise the limit\')" @click="act(\'raisePresenterCap\')"></q-btn>' +
            '<q-btn v-if="host && onStage" flat dense no-caps icon="sym_o_cancel_presentation" :label="t(\'Stop presentation\')" @click="stopPresentation"></q-btn>' +
            '<q-btn v-if="host" flat dense no-caps color="negative" icon="sym_o_stop_circle" :label="t(\'End\')" @click="end"></q-btn></div>' +
            // a host's settings (§2.5, §2.10): the size, guests watching, and the presenter changing its own size
            '<div v-if="host" class="row items-center q-gutter-xs q-mt-xs m-call-presenter-settings">' +
            '<q-select dense outlined emit-value map-options :model-value="panelSize || p.size" :options="sizeOptions" :label="t(\'Size\')" style="min-width:9rem" @update:model-value="changeSize"></q-select>' +
            '<template v-if="panelSize === \'custom\'"><q-input dense outlined type="number" style="width:6rem" v-model.number="custom.width" :label="t(\'Width\')"></q-input>' +
            '<q-input dense outlined type="number" style="width:6rem" v-model.number="custom.height" :label="t(\'Height\')"></q-input>' +
            '<q-toggle v-model="custom.scale2" :label="t(\'Scale 2\')"></q-toggle><q-btn flat dense no-caps :label="t(\'Apply\')" @click="applyCustomSize"></q-btn></template>' +
            '<q-toggle :model-value="!!p.guestsView" :label="t(\'Guests may watch\')" @update:model-value="(v) => setToggle(\'guestsView\', v)"></q-toggle>' +
            '<q-toggle :model-value="!!p.agentMayResize" :label="t(\'Let the presenter change its size\')" @update:model-value="(v) => setToggle(\'agentMayResize\', v)"></q-toggle></div>' +
            '<form class="row q-gutter-xs q-mt-xs" @submit.prevent="sendRequest"><q-input dense outlined class="col" v-model="requestText" :label="t(\'Ask Assist to…\')"></q-input>' +
            '<q-btn unelevated no-caps color="primary" type="submit" :disable="!requestText.trim()" :label="t(\'Send\')"></q-btn></form>' +
            '<q-list v-if="queue.length" dense class="q-mt-xs"><q-item-label header>{{t(\'Requests\')}}</q-item-label>' +
            '<q-item v-for="r in queue" :key="r.presenterRequestId"><q-item-section><q-item-label>{{r.text}}</q-item-label>' +
            '<q-item-label caption>{{r.requestedByName || r.requestedBy}} · {{r.status === \'running\' ? t(\'running\') : t(\'waiting\')}}</q-item-label></q-item-section>' +
            '<q-item-section v-if="host" side><q-btn flat dense no-caps :label="r.status === \'running\' ? t(\'Cancel\') : t(\'Drop\')" @click="act(r.status === \'running\' ? \'cancelPresenterRequest\' : \'dropPresenterRequest\', {presenterRequestId: r.presenterRequestId})"></q-btn></q-item-section></q-item></q-list>' +
            '<q-list v-if="host && asks.length" dense class="q-mt-xs"><q-item-label header>{{t(\'Asks\')}}</q-item-label>' +
            '<q-item v-for="r in asks" :key="r.presenterRequestId"><q-item-section><q-item-label>{{r.text}}</q-item-label><q-item-label caption>{{r.requestedByName || r.requestedBy}}</q-item-label></q-item-section>' +
            '<q-item-section side class="row no-wrap"><q-btn flat dense no-caps :label="t(\'Approve once\')" @click="act(\'decidePresenterAsk\', {presenterRequestId: r.presenterRequestId, decision: \'once\'})"></q-btn>' +
            '<q-btn flat dense no-caps :label="t(\'Approve and make director\')" @click="act(\'decidePresenterAsk\', {presenterRequestId: r.presenterRequestId, decision: \'director\'})"></q-btn>' +
            '<q-btn flat dense no-caps color="negative" :label="t(\'Decline\')" @click="act(\'decidePresenterAsk\', {presenterRequestId: r.presenterRequestId, decision: \'decline\'})"></q-btn></q-item-section></q-item></q-list>' +
            '<div v-if="host" class="row items-center q-gutter-xs q-mt-xs"><span class="text-caption">{{t(\'Directors\')}}:</span>' +
            '<q-chip v-for="userId in directors" :key="userId" dense removable @remove="act(\'revokePresenterDirector\', {userId})">{{nameOf(userId)}}</q-chip>' +
            '<q-select v-if="candidates.length" dense outlined emit-value map-options v-model="directorId" :options="candidates" :label="t(\'Name a director\')" style="min-width:12rem"></q-select>' +
            '<q-btn v-if="directorId" flat dense no-caps :label="t(\'Add\')" @click="grant"></q-btn></div>' +
            '<q-expansion-item v-if="acts.length" dense :label="t(\'What it did\')" class="q-mt-xs"><q-list dense>' +
            '<q-item v-for="(a, i) in acts" :key="i"><q-item-section><q-item-label class="text-caption">{{a.summary || (a.tool + \' \' + (a.action || \'\'))}}</q-item-label>' +
            '<q-item-label caption>{{a.by ? nameOf(a.by) + \' · \' : \'\'}}{{a.url}}</q-item-label></q-item-section></q-item></q-list></q-expansion-item>' +
            '<div v-if="refusal" role="alert" class="text-negative text-caption">{{refusal}}</div></q-card>' +
            // Ask the presenter (§2.6): a host approves it in the panel
            '<form v-if="canAsk" class="m-call-presenter-ask row q-gutter-xs q-mb-sm" @submit.prevent="sendAsk">' +
            '<q-input dense outlined class="col" v-model="askText" :label="t(\'Ask the presenter\')"></q-input>' +
            '<q-btn flat no-caps type="submit" :disable="!askText.trim()" :label="t(\'Ask\')"></q-btn></form>' +
            '</div>'
    };

    // A video element bound to a stream; muted for the user's own.
    components["m-call-video"] = {
        name: "mCallVideo",
        props: { stream: Object, muted: Boolean, mirror: Boolean },
        watch: { stream() { this.bind(); } },
        mounted() { this.bind(); },
        methods: {
            bind() {
                const el = this.$refs.video;
                if (el && el.srcObject !== this.stream) el.srcObject = this.stream || null;
            }
        },
        template: '<video ref="video" autoplay playsinline :muted="muted" class="m-call-video" :style="mirror ? \'transform:scaleX(-1)\' : \'\'"></video>'
    };

    // A voice agent's face (docs/interfaces/Call-Agent.md): what the app's setAgentFace(fn) draws in el, taken down with it.
    components["m-call-agent-face"] = {
        name: "mCallAgentFace",
        props: { legId: String, userId: String, name: String, version: Number },
        watch: { version() { this.mount(); }, legId() { this.mount(); } },
        mounted() { this.mount(); },
        beforeUnmount() { this.unmount(); },
        methods: {
            mount() {
                this.unmount();
                const draw = moqui.call.agentFace;
                if (!draw || !this.$refs.el) return;
                try {
                    this.down = draw(this.$refs.el, { legId: this.legId, userId: this.userId || null, name: this.name || "" });
                } catch (err) {
                    console.warn("call agent face failed", err);
                }
            },
            unmount() {
                if (typeof this.down === "function") {
                    try { this.down(); } catch (err) { console.warn("call agent face did not close", err); }
                }
                this.down = null;
            }
        },
        template: '<div ref="el" class="m-call-agent-face relative-position"></div>'
    };

    // An audio element for one remote: it lives in the dock, so the call is heard on every screen.
    components["m-call-audio"] = {
        name: "mCallAudio",
        props: { stream: Object, sinkId: String },
        computed: {
            // the volume of whose stream it is (setVolume)
            volume() {
                const legId = call.legOfStream(this.stream);
                return legId ? call.volumeOf(legId) : 1;
            }
        },
        watch: { stream() { this.bind(); }, sinkId() { this.bind(); }, volume() { this.bind(); } },
        mounted() { this.bind(); },
        beforeUnmount() { if (this.$refs.audio) call.dropGain(this.$refs.audio); },
        methods: {
            bind() {
                const el = this.$refs.audio;
                if (!el) return;
                if (el.srcObject !== this.stream) el.srcObject = this.stream || null;
                call.hear(el, this.stream || null, this.volume);
                if (this.sinkId && el.setSinkId) el.setSinkId(this.sinkId).catch(() => null);
            }
        },
        template: '<audio ref="audio" autoplay></audio>'
    };

    // The network of the call this page is in (plans/archive/Comms-Messaging.md §8.3 item 14): a quality icon from getStats
    // (moqui.call.sample), "Reconnecting" while the path is restarted or joined again, and "Your network is weak" when
    // this side's uplink is the cause; the tooltip has the numbers, the media server's estimate and the path.
    components["m-call-network"] = {
        name: "mCallNetwork",
        data() { return { call: state }; },
        computed: {
            net() { return this.call.network || {}; },
            reconnecting() { return this.call.phase === "reconnecting"; },
            icon() {
                if (this.reconnecting) return "sym_o_sync";
                return this.net.level === "poor" ? "sym_o_signal_cellular_alt_1_bar" : this.net.level === "fair" ? "sym_o_signal_cellular_alt_2_bar" : "sym_o_signal_cellular_alt";
            },
            color() { return this.reconnecting ? "warning" : this.net.level === "poor" ? "negative" : this.net.level === "fair" ? "warning" : "positive"; },
            label() {
                if (this.reconnecting) return t("Reconnecting…");
                return this.net.weak ? t("Your network is weak") : "";
            },
            levelText() {
                return this.net.level === "poor" ? t("Poor connection") : this.net.level === "fair" ? t("Fair connection") : this.net.level === "good" ? t("Good connection") : t("Connecting");
            },
            tip() {
                const n = this.net;
                const parts = [this.levelText];
                if (n.loss != null) parts.push(t("Loss") + " " + Math.round(n.loss * 100) + "%");
                if (n.rtt) parts.push(t("Round trip") + " " + Math.round(n.rtt * 1000) + " ms");
                if (n.jitter) parts.push(t("Jitter") + " " + Math.round(n.jitter * 1000) + " ms");
                if (this.call.quality) parts.push(this.call.quality + " kbps");
                if (this.call.path) parts.push(this.call.path === "direct" ? t("Straight to the other person") : t("Through the server"));
                return parts.join(" · ");
            }
        },
        template: '<span class="m-call-network row items-center no-wrap q-gutter-xs" role="status" aria-live="polite">' +
            '<q-icon :name="icon" :color="color" size="20px" :aria-label="levelText"><q-tooltip>{{tip}}</q-tooltip></q-icon>' +
            '<span v-if="label" class="text-caption" :class="net.weak && !reconnecting ? \'text-negative\' : \'text-warning\'">{{label}}</span></span>'
    };

    // The recording indicator's text (W5): recording, or why it is paused.
    function recordingText(recording) {
        if (!recording) return "";
        if (recording.state === "recording") return t("Recording");
        if (recording.pauseReason === "ack") return t("Recording paused: waiting for everyone to acknowledge");
        if (recording.pauseReason === "withdrawn") return t("Recording paused: someone withdrew consent");
        return t("Recording paused");
    }
    moqui.callRecordingText = recordingText;

    // a text with its {name} places filled in
    function fillIn(text, values) {
        return String(text).replace(/\{(\w+)\}/g, (all, key) => (values && values[key] != null ? String(values[key]) : all));
    }
    // The call's E2EE label (plans/archive/Comms-Messaging.md §6.2): moqui.chat.e2eeLabel's call states (call-encrypted, call-phone,
    // call), with the short text of the call's header; the same words where the chat store is not loaded (a guest's page).
    function callLabel(view) {
        const e2ee = !!(view && view.e2ee);
        const phone = !!view && (view.kind === "phone" || (view.participants || []).some((p) => p.identity === "phone"));
        const label = moqui.chat && moqui.chat.e2eeLabel ? moqui.chat.e2eeLabel({ call: { e2ee, phone } })
            : { state: e2ee ? "call-encrypted" : phone ? "call-phone" : "call", lock: e2ee, icon: e2ee ? "sym_o_lock" : "sym_o_lock_open",
                banner: e2ee ? t("This call is end-to-end encrypted.") : phone ? t("Phone calls are not end-to-end encrypted.")
                    : t("This call is encrypted to the server, not end to end.") };
        const short = label.lock ? t("End-to-end encrypted") : phone ? t("Not end-to-end encrypted") : t("Encrypted to the server");
        return Object.assign({}, label, { short });
    }

    function elapsedText(since) {
        if (!since) return "";
        const seconds = Math.max(0, Math.floor((Date.now() - since) / 1000));
        const m = Math.floor(seconds / 60);
        const s = String(seconds % 60).padStart(2, "0");
        return m >= 60 ? Math.floor(m / 60) + ":" + String(m % 60).padStart(2, "0") + ":" + s : m + ":" + s;
    }

    // The buttons of who is in a call with another tab or device: the one that moves it from there names which, where there
    // are two, and the words say what each does
    const moveLabel = (legs, i) => (legs.length > 1 && legs[i].tab ? t("Move here from tab {tab}").replace("{tab}", legs[i].tab) : t("Move to this device"));
    const hereTooText = () => t("Moving takes the call here, and the other tab or device leaves it. Joining here too keeps both in it: this tab starts with its microphone and camera off.");

    // so long the bar of a call elsewhere is whole, each time it is shown
    const WHOLE_MS = 10000;
    // The shell's part of calls: the ring bar, the LiveCall window off the call's own screen, and the call's audio.
    components["m-call-dock"] = {
        name: "mCallDock",
        data() {
            return { call: state, now: Date.now(), timer: null, quick: { open: false, view: null, text: "" },
                // the bars of calls elsewhere: until when each is whole, and those put away in this tab; how far the page's own
                // foot reaches up, which nothing of a call lies over
                wholeUntil: {}, putAway: {}, foot: 0 };
        },
        computed: {
            ringingCalls() {
                return this.call.ringing.map((id) => this.call.calls[id]).filter((view) => view);
            },
            // calls the user is in that this page has no media for, but the one whose lobby shows: that says so and has the
            // same buttons
            elsewhere() {
                return Object.values(this.call.calls).filter((view) => moqui.call.inWithoutThis(view) && !this.lobbies.includes(view.callSessionId));
            },
            // each is a bar over the page's head for as long as it takes to read, then a button at the foot that unfolds it
            elsewhereSeen() { return this.elsewhere.filter((view) => !this.putAway[view.callSessionId]); },
            elsewhereWhole() { return this.elsewhereSeen.filter((view) => !(this.wholeUntil[view.callSessionId] < this.now)); },
            elsewhereFolded() { return this.elsewhereSeen.filter((view) => this.wholeUntil[view.callSessionId] < this.now); },
            // the calls whose own screen, or whose panel, is open, and those a page has a lobby of its own for
            lobbies() {
                const params = this.$root.currentParameters || {};
                const list = this.$root.currentPathList || [];
                return [list[list.length - 1] === "Call" ? String(params.callSessionId || "") : null, this.panelShown ? this.call.panel : null].filter((id) => id).concat(Object.keys(this.call.lobbies));
            },
            remotes() {
                return Object.values(this.call.remotes).filter((r) => !call.isScreenLeg(r.legId));
            },
            onCallScreen() {
                const params = this.$root.currentParameters || {};
                const list = this.$root.currentPathList || [];
                return list[list.length - 1] === "Call" && params.callSessionId === this.call.current;
            },
            // the side panel of a call on a desktop (moqui.call.show), unless its own screen is open
            panelShown() {
                const id = this.call.panel;
                if (!id) return false;
                const params = this.$root.currentParameters || {};
                const list = this.$root.currentPathList || [];
                return !(list[list.length - 1] === "Call" && params.callSessionId === id);
            },
            onScreen() {
                return this.onCallScreen || (this.panelShown && this.call.panel === this.call.current) || this.floatShown;
            },
            // the call off its screen and its panel in a window of the float layer (Terminal-Fancy2 §4.8), where windows
            // float (600 px and wider); the small card below that
            floating() {
                return !!(this.call.current && !this.onCallScreen && !this.panelShown && this.call.pip !== "window" && moqui.floats && moqui.floats.canFloat());
            },
            floatTarget() { return this.floating && moqui.floats ? moqui.floats.target("call", this.call.current) : null; },
            floatShown() {
                const f = this.floating && moqui.floats ? moqui.floats.find("call", this.call.current) : null;
                return !!(f && !f.minimized && !f.hidden);
            },
            // the small window at the page's foot, where no window floats, and whether it is folded
            small() { return !!(this.call.current && !this.onCallScreen && !this.panelShown && this.call.pip !== "window" && !this.floating); },
            folded() { return this.small && this.call.smallFolded; },
            // the call's window minimized, hidden or folded: it shows nobody, which a wish (moqui.call.wish) goes by
            windowAway() { return (this.floating && !this.floatShown) || this.folded; },
            current() {
                return this.call.current ? this.call.calls[this.call.current] : null;
            },
            // the LiveCall window shows a screen share, else the speaker, else anyone with video
            speaker() {
                const shared = this.remotes.find((r) => r.screen);
                if (shared) return { stream: shared.screen };
                const speaking = this.remotes.find((r) => r.legId === this.call.speaker && r.stream && r.stream.getVideoTracks().length);
                return speaking || this.remotes.find((r) => r.stream && r.stream.getVideoTracks().length) || null;
            },
            elapsed() {
                return this.now && elapsedText(this.call.startedAt);
            },
            quickTexts() { return moqui.call.quickTexts(); },
            hereTooText() { return hereTooText(); },
            canPip() { return !!root.documentPictureInPicture; },
            hasVideo() { return !!(this.call.localStream && this.call.localStream.getVideoTracks().length) && !this.call.cameraOff; }
        },
        watch: {
            // off the call's screen and its panel only the LiveCall window's speaker is shown: the others' video is not received
            onScreen: { immediate: true, handler(on) { moqui.call.setOffScreen(!on); } },
            small(on) { if (on) this.$nextTick(() => this.measureFoot()); },
            elsewhere: { immediate: true, handler(views) {
                const until = {};
                for (const { callSessionId } of views) until[callSessionId] = this.wholeUntil[callSessionId] || Date.now() + WHOLE_MS;
                this.wholeUntil = until;
                this.$nextTick(() => this.measureFoot());
            } },
            windowAway: { immediate: true, handler(away) { moqui.call.setWindowAway(away); } },
            // the call's window opens off its screen and its panel, and goes when the call does or is shown elsewhere
            floating: { immediate: true, handler(on) { this.syncFloat(on); } },
            // a video moved into the window plays on (a move of a media element pauses it)
            floatTarget(target) { if (target) this.$nextTick(() => this.playVideos()); },
            // the page's content keeps clear of the side panel
            panelShown: { immediate: true, handler(on) {
                const el = root.document && root.document.documentElement;
                if (el && el.classList) el.classList.toggle("m-call-panel-open", !!on);
            } }
        },
        mounted() {
            this.timer = setInterval(() => this.tick(), 1000);
            this.onResize = () => this.measureFoot();
            root.addEventListener("resize", this.onResize);
        },
        beforeUnmount() {
            clearInterval(this.timer);
            root.removeEventListener("resize", this.onResize);
            const el = root.document && root.document.documentElement;
            if (el && el.classList) el.classList.remove("m-call-panel-open");
        },
        methods: {
            t,
            // who rings: as the ring said it, else the host or who began the call, and never the user
            fromName(view) {
                const host = (view.participants || []).find((p) => p.role === "host" && p.userId !== moqui.call.me);
                return this.call.callers[view.callSessionId] || (host && host.displayName) || (view.startedByUserId !== moqui.call.me && view.startedByName) || t("Someone");
            },
            titleOf(view) { return moqui.call.titleOf(view); },
            tick() {
                this.now = Date.now();
                if (this.small || this.elsewhereFolded.length) this.measureFoot();
                // a bar being used, by the pointer or the keyboard, stays
                const bars = this.$refs.elsewhere;
                if (bars && this.elsewhereWhole.length && bars.matches(":hover, :focus-within")) this.elsewhereWhole.forEach((view) => this.unfold(view));
            },
            unfold(view) {
                this.now = Date.now();
                this.wholeUntil[view.callSessionId] = this.now + WHOLE_MS;
            },
            // where a page's own foot begins that is used while it is read (data-page-foot: the composer of a chat), over the
            // shell's own (moqui.footHeight, the player), above which Quasar puts what is sticky
            measureFoot() {
                const height = root.innerHeight || 0;
                const tops = Array.from(root.document.querySelectorAll("[data-page-foot]"), (el) => el.getBoundingClientRect())
                    .filter((r) => r.width && r.bottom > height / 2 && r.top < height).map((r) => r.top);
                this.foot = tops.length ? Math.max(0, Math.round(height - Math.min(...tops) - (moqui.footHeight || 0))) : 0;
            },
            // a call rings while this page is in another (call waiting)
            waiting(view) { return !!this.call.current && this.call.current !== view.callSessionId; },
            answer(view, video) { moqui.call.answer(view.callSessionId, video); },
            holdAndAnswer(view) { moqui.call.holdAndAnswer(view.callSessionId, view.video); },
            endAndAnswer(view) { moqui.call.endAndAnswer(view.callSessionId, view.video); },
            // the desktop client's app window answers in its main window (moqui.call.answer), which owns the calls
            answerLabel(view, audioOnly) {
                const shell = moqui.call.inAppWindow();
                if (audioOnly) return shell ? t("Answer with audio only in the app's Calls") : t("Answer with audio only");
                return shell ? t("Answer in the app's Calls") : t("Answer");
            },
            // the desktop client's app window does not end the main window's call (its Return opens it there)
            canLeaveElsewhere() { return !moqui.call.inAppWindow(); },
            decline(view) { moqui.call.decline(view.callSessionId); },
            declineWith(view, text) { moqui.call.declineWithText(view.callSessionId, text); },
            writeMessage(view) { this.quick = { open: true, view, text: "" }; },
            sendQuick() {
                const q = this.quick;
                this.quick = { open: false, view: null, text: "" };
                if (q.view && q.text.trim()) moqui.call.declineWithText(q.view.callSessionId, q.text);
            },
            back() { if (this.call.current) moqui.call.show(this.call.current); },
            // a call the user is in on another device (its socket open there) moves here; one whose page is gone joins again
            elsewhereLive(view) { return moqui.call.legElsewhere(view); },
            elsewhereLegs(view) { return moqui.call.legsElsewhere(view); },
            moveLabel,
            joinHereToo(view) { moqui.call.joinHereToo(view.callSessionId); },
            returnTo(view) { moqui.call.open(view.callSessionId); },
            moveHere(view, leg) { moqui.call.moveHere(view.callSessionId, leg ? { fromLegId: leg.callLegId } : null); },
            openLobby() { const id = this.call.lobbyNotice && this.call.lobbyNotice.callSessionId; this.call.lobbyNotice = null; if (id) moqui.call.open(id); },
            leaveElsewhere(view) { moqui.call.leaveElsewhere(view); },
            leave() { moqui.call.leave(); },
            // the call's window: its kind once, and the window open while the call floats, ended when it does not
            syncFloat(on) {
                const floats = moqui.floats;
                if (!floats) return;
                if (!floats.kinds.call) {
                    floats.register("call", {
                        title: () => moqui.call.titleOf(this.current),
                        icon: "sym_o_call",
                        dot: () => (this.call.muted ? "warning" : "positive"),
                        defaultSize: { w: 360, h: 440 },
                        minSize: { w: 280, h: 300 },
                        place: "right",
                        // a call's media are never in Assist's reach
                        inReach: false,
                        // Close minimizes: the call goes on
                        close: () => true,
                        // Dock: the side panel where the page is wide, else the Call screen (moqui.call.show)
                        dock: (shown, key) => { if (shown && this.call.current === key) moqui.call.show(key); },
                        home: () => {
                            const area = floats.state.area;
                            const w = Math.min(380, area.w);
                            return { edge: "right", rect: { x: area.x + area.w - w, y: area.y, w, h: area.h } };
                        },
                        actions: () => [{ id: "leave", icon: "sym_o_call_end", label: t("Leave"), run: () => this.leave() }]
                    });
                }
                const open = floats.state.floats.filter((f) => f.kind === "call");
                open.filter((f) => !on || f.key !== this.call.current).forEach((f) => floats.end(f.id, false));
                if (on && !floats.find("call", this.call.current)) floats.open("call", this.call.current);
            },
            playVideos() {
                const body = moqui.floats && moqui.floats.bodyOf("call", this.call.current);
                if (body) body.querySelectorAll("video").forEach((video) => { if (video.paused) video.play().catch(() => {}); });
            }
        },
        template:
            '<div class="m-call-dock">' +
            // the call in its window (Terminal-Fancy2 §4.8): the compact call, teleported into the window's body
            '<teleport v-if="floatTarget" :to="floatTarget"><m-call :call-session-id="call.current" float></m-call></teleport>' +
            '<m-call-audio v-for="r in remotes" :key="\'a\' + r.legId" :stream="r.stream" :sink-id="call.settings.audioOut"></m-call-audio>' +
            '<m-call-audio v-for="r in remotes" :key="\'s\' + r.legId" :stream="r.screen" :sink-id="call.settings.audioOut"></m-call-audio>' +
            '<q-page-sticky v-if="ringingCalls.length" position="top" :offset="[0, 8]" style="z-index:2600">' +
            '<q-card v-for="view in ringingCalls" :key="view.callSessionId" class="m-call-ring q-mb-sm" style="min-width:300px;max-width:96vw">' +
            '<q-card-section class="row items-center no-wrap q-py-sm">' +
            '<q-icon :name="view.video ? \'sym_o_videocam\' : \'sym_o_call\'" size="28px" class="q-mr-sm"></q-icon>' +
            '<div class="col"><div class="text-subtitle2">{{fromName(view)}}</div><div v-if="view.roomName" class="text-caption m-call-ring-room">{{view.roomName}}</div><div class="text-caption m-muted">{{view.video ? t(\'Video call\') : t(\'Audio call\')}}<span v-if="view.e2ee"> · <q-icon name="sym_o_lock" size="14px"></q-icon> {{t(\'End-to-end encrypted\')}}</span></div>' +
            '<div v-if="waiting(view)" class="text-caption text-warning m-call-waiting">{{t(\'You are in another call\')}}</div>' +
            '<m-call-context :call-session-id="view.callSessionId" dense></m-call-context></div>' +
            '<template v-if="!waiting(view)">' +
            '<q-btn round unelevated color="positive" icon="sym_o_call" class="q-ml-sm" :aria-label="answerLabel(view)" @click="answer(view, view.video)"><q-tooltip>{{answerLabel(view)}}</q-tooltip></q-btn>' +
            '<q-btn v-if="view.video" round flat color="positive" icon="sym_o_mic" class="q-ml-xs" :aria-label="answerLabel(view, true)" @click="answer(view, false)"><q-tooltip>{{answerLabel(view, true)}}</q-tooltip></q-btn></template>' +
            '<q-btn v-if="view.kind !== \'phone\'" round flat icon="sym_o_sms" class="q-ml-xs m-call-quick" :aria-label="t(\'Decline with a message\')"><q-tooltip>{{t(\'Decline with a message\')}}</q-tooltip>' +
            '<q-menu><q-list dense style="min-width:240px"><q-item v-for="text in quickTexts" :key="text" clickable v-close-popup @click="declineWith(view, text)"><q-item-section>{{text}}</q-item-section></q-item>' +
            '<q-separator></q-separator><q-item clickable v-close-popup @click="writeMessage(view)"><q-item-section avatar><q-icon name="sym_o_edit"></q-icon></q-item-section><q-item-section>{{t(\'Write a message\')}}</q-item-section></q-item></q-list></q-menu></q-btn>' +
            '<q-btn round unelevated color="negative" icon="sym_o_call_end" class="q-ml-xs" :aria-label="t(\'Decline\')" @click="decline(view)"><q-tooltip>{{t(\'Decline\')}}</q-tooltip></q-btn>' +
            "</q-card-section>" +
            // call waiting: hold the call this page is in and answer, or end it and answer
            '<q-card-actions v-if="waiting(view)" align="right" class="q-pt-none">' +
            '<q-btn flat no-caps color="negative" icon="sym_o_call_end" :label="t(\'End and answer\')" @click="endAndAnswer(view)"></q-btn>' +
            '<q-btn unelevated no-caps color="positive" icon="sym_o_phone_paused" :label="t(\'Hold and answer\')" @click="holdAndAnswer(view)"></q-btn></q-card-actions>' +
            "</q-card></q-page-sticky>" +
            '<q-dialog :model-value="quick.open" @update:model-value="v => { if (!v) quick.open = false }"><q-card style="min-width:320px">' +
            '<q-card-section class="text-h6">{{t(\'Decline with a message\')}}</q-card-section>' +
            '<q-card-section class="q-pt-none"><q-input v-model="quick.text" autofocus outlined dense autogrow maxlength="500" :label="t(\'Message\')" @keyup.enter="sendQuick"></q-input></q-card-section>' +
            '<q-card-actions align="right"><q-btn flat no-caps :label="t(\'Cancel\')" @click="quick.open = false"></q-btn>' +
            '<q-btn unelevated no-caps color="primary" :disable="!quick.text.trim()" :label="t(\'Decline and send\')" @click="sendQuick"></q-btn></q-card-actions></q-card></q-dialog>' +
            // the call on hold (call waiting): back to it (the call here goes on hold in its place), or leave it
            '<q-page-sticky v-if="call.held && !ringingCalls.length" position="top" :offset="[0, 8]" style="z-index:2070">' +
            '<q-banner dense rounded class="m-tonal m-call-held"><template v-slot:avatar><q-icon name="sym_o_phone_paused" color="warning"></q-icon></template>' +
            '{{t(\'On hold\')}}: {{call.held.name || t(\'Call\')}}' +
            '<template v-slot:action><q-btn flat no-caps color="primary" :label="call.current ? t(\'Swap\') : t(\'Resume\')" @click="moquiCall().resume()"></q-btn>' +
            '<q-btn flat no-caps color="negative" :label="t(\'Leave\')" @click="moquiCall().leaveHeld()"></q-btn></template></q-banner></q-page-sticky>' +
            '<q-page-sticky v-if="elsewhereWhole.length && !ringingCalls.length && !onCallScreen" position="top" :offset="[0, call.held ? 64 : 8]" style="z-index:2050"><div ref="elsewhere">' +
            '<q-banner v-for="view in elsewhereWhole" :key="\'e\' + view.callSessionId" dense rounded class="m-tonal q-mb-sm m-call-elsewhere">' +
            '<template v-slot:avatar><q-icon name="sym_o_call"></q-icon></template>' +
            '{{call.movedAway && call.movedAway.callSessionId === view.callSessionId ? t(\'The call moved to your other device\') : t(\'You are in a call\')}}: {{titleOf(view)}}' +
            '<div v-if="elsewhereLive(view)" class="text-caption m-muted">{{hereTooText}}</div>' +
            '<template v-slot:action><q-btn v-for="(leg, i) in elsewhereLegs(view)" :key="leg.callLegId" flat no-caps color="primary" icon="sym_o_devices" :label="moveLabel(elsewhereLegs(view), i)" @click="moveHere(view, leg)"></q-btn>' +
            '<q-btn v-if="elsewhereLive(view)" flat no-caps color="primary" icon="sym_o_add_call" class="m-call-here-too" :label="t(\'Join here too\')" @click="joinHereToo(view)"></q-btn>' +
            '<q-btn v-else flat no-caps :label="t(\'Return to the call\')" @click="returnTo(view)"></q-btn>' +
            '<q-btn v-if="canLeaveElsewhere()" flat no-caps color="negative" :label="t(\'Leave\')" @click="leaveElsewhere(view)"></q-btn>' +
            '<q-btn flat round dense icon="sym_o_close" class="m-call-put-away" :aria-label="t(\'Do not show this here again\')" @click="putAway[view.callSessionId] = true"><q-tooltip>{{t(\'Do not show this here again\')}}</q-tooltip></q-btn></template></q-banner></div></q-page-sticky>' +
            // what is left of it once it was read: a button at the foot, above the small window and what the page has there
            '<q-page-sticky v-if="elsewhereFolded.length && !ringingCalls.length && !onCallScreen" position="bottom-right" :offset="[16, foot + (small ? 72 : 16)]" style="z-index:2000">' +
            '<q-btn v-for="view in elsewhereFolded" :key="\'f\' + view.callSessionId" rounded no-caps icon="sym_o_call" class="m-tonal m-call-elsewhere-folded" :label="titleOf(view)" :aria-label="t(\'You are in a call\') + \': \' + titleOf(view)" @click="unfold(view)"></q-btn></q-page-sticky>' +
            '<q-page-sticky v-if="call.lobbyNotice && !onCallScreen && !ringingCalls.length" position="top" :offset="[0, 8]" style="z-index:2060">' +
            '<q-banner dense rounded class="m-tonal"><template v-slot:avatar><q-icon name="sym_o_person_add"></q-icon></template>' +
            '{{call.lobbyNotice.guestName}} {{t(\'is waiting to join your call\')}}' +
            '<template v-slot:action><q-btn flat no-caps :label="t(\'Open the call\')" @click="openLobby"></q-btn>' +
            '<q-btn flat round dense icon="sym_o_close" :aria-label="t(\'Close\')" @click="call.lobbyNotice = null"></q-btn></template></q-banner></q-page-sticky>' +
            // the side panel on a desktop: the call beside the screen the user is on
            '<q-page-sticky v-if="panelShown" position="right" expand style="z-index:2000">' +
            '<div class="m-call-panel q-pa-sm" style="width:380px;height:100%;overflow:auto;border-left:1px solid rgba(128,128,128,.3)" :class="$q.dark.isActive ? \'bg-dark\' : \'bg-white\'">' +
            '<m-call :call-session-id="call.panel" panel></m-call></div></q-page-sticky>' +
            // the floating window: the call off its screen and its panel (where the browser has no picture-in-picture
            // window, this is the small call window)
            '<q-page-sticky v-if="small" position="bottom-right" :offset="[16, foot + 16]" style="z-index:2000">' +
            '<q-card class="m-live-call" :class="{\'is-folded\': folded}" data-call-keys :style="folded ? \'\' : \'width:320px\'">' +
            '<template v-if="!folded"><div class="m-live-call-media cursor-pointer" style="height:180px;background:#000" @click="back">' +
            '<m-call-video v-if="speaker" :stream="speaker.stream" muted style="width:100%;height:100%;object-fit:cover"></m-call-video>' +
            '<div v-else class="fit flex flex-center text-white text-subtitle1">{{titleOf(current)}}</div>' +
            "</div>" +
            '<div v-if="call.stage.kind===\'follow\'" class="q-px-sm"><m-call-presentation :view="current"></m-call-presentation></div>' +
            '<q-btn v-else-if="moquiCall().followPath($root.currentLinkUrl)" flat dense icon="sym_o_present_to_all" :label="t(\'Present this screen\')" @click="moquiCall().requestPresentation(\'follow\')"/></template>' +
            '<q-card-actions class="q-py-xs no-wrap">' +
            '<q-btn flat dense no-caps class="m-live-call-fold" :icon="folded ? \'sym_o_expand_less\' : \'sym_o_expand_more\'" :label="elapsed" :aria-expanded="folded ? \'false\' : \'true\'" :aria-label="(folded ? t(\'Show the call\') : t(\'Fold the call\')) + \': \' + titleOf(current)" @click="call.smallFolded = !folded"></q-btn><q-space></q-space>' +
            '<q-btn v-if="!call.settings.pushToTalk" flat round dense :icon="call.muted ? \'sym_o_mic_off\' : \'sym_o_mic\'" :aria-label="t(\'Mute\')" @click="$event.stopPropagation(); moquiCall().toggleMute()"></q-btn>' +
            '<q-btn v-else flat round dense :color="call.talking ? \'positive\' : \'grey-8\'" :icon="call.talking ? \'sym_o_mic\' : \'sym_o_mic_off\'" class="m-call-talk" :aria-label="t(\'Hold to talk\')" :aria-pressed="call.talking ? \'true\' : \'false\'" @pointerdown.stop="moquiCall().talkDown()" @pointerup="moquiCall().talkUp()" @pointercancel="moquiCall().talkUp()" @pointerleave="moquiCall().talkUp()" @contextmenu.prevent @click.stop><q-tooltip>{{call.talkHint ? t(\'You are speaking: hold Space or this button to talk\') : t(\'Hold to talk (Space)\')}}</q-tooltip><q-badge v-if="call.talkHint" floating color="warning" rounded class="m-call-talk-hint"></q-badge></q-btn>' +
            '<q-btn v-if="!folded || hasVideo" flat round dense :icon="hasVideo ? \'sym_o_videocam\' : \'sym_o_videocam_off\'" :aria-label="hasVideo ? t(\'Turn off video\') : t(\'Turn on video\')" @click="moquiCall().toggleVideo()"></q-btn>' +
            '<q-btn v-if="canPip && !folded" flat round dense icon="sym_o_picture_in_picture_alt" :aria-label="t(\'Picture in picture\')" @click="moquiCall().openPip()"></q-btn>' +
            '<q-btn flat round dense color="negative" icon="sym_o_call_end" :aria-label="t(\'Leave\')" @click="leave"></q-btn>' +
            "</q-card-actions></q-card></q-page-sticky>" +
            "</div>"
    };
    components["m-call-dock"].methods.moquiCall = () => moqui.call;

    // the control on the tile of the user's own other tab: its sound, off at first
    const HEAR = '<q-btn v-if="tile.own" flat dense no-caps size="sm" text-color="white" class="absolute-bottom-right q-ma-xs m-call-hear-tab" :icon="tile.heard ? \'sym_o_volume_up\' : \'sym_o_volume_off\'" :aria-pressed="tile.heard ? \'true\' : \'false\'" :label="tile.heard ? t(\'Stop hearing this tab\') : t(\'Hear this tab\')" @click="hearTab(tile)"></q-btn>';
    // Whether a Call screen's address asks to join its call to listen (listenOnly=true: moqui.call.toShell)
    const listensTo = (query, callSessionId) => String(query.listenOnly) === "true" && String(query.callSessionId) === String(callSessionId);
    // What other apps add to a call (the slot call-actions of the Comms app's Call screen), wherever the call is shown: the
    // screen that they are declared for, and what they are told of the call
    const extOf = (view, callSessionId) => ({ callSessionId, chatRoomId: (view && view.chatRoomId) || null, kind: (view && view.kind) || null, status: (view && view.status) || null });
    const callPath = () => moqui.call.base() + "/Call";
    // The lobby and the call view of one call: what a Call screen shows.
    components["m-call"] = {
        name: "mCall",
        // panel: shown in the side panel of a desktop (m-call-dock), in the compact layout a phone has full screen
        props: { callSessionId: String, panel: Boolean, float: Boolean },
        data() {
            // video off when the screen's query asks (video=false: an app window's Answer with audio only, moqui.call.toShell)
            const query = (this.$root && this.$root.currentParameters) || {};
            const asked = String(query.video) !== "false" && !listensTo(query, this.callSessionId);
            return { call: state, view: null, loading: false, preview: null, devices: [], level: 0, meter: null,
                // off too where this page left the call, and where who started it asked for a voice call
                video: asked && !call.left.has(this.callSessionId) && call.asked[this.callSessionId] !== false,
                now: Date.now(), timer: null, answered: false, transcriptSave: false };
        },
        computed: {
            inThis() { return this.call.current === this.callSessionId; },
            // joined from here to listen: the lobby opens no device but a camera the user turns on, and Join asks for none
            listenOnly() { return listensTo((this.$root && this.$root.currentParameters) || {}, this.callSessionId); },
            remotes() { return Object.values(this.call.remotes).filter((r) => !call.isScreenLeg(r.legId) && !call.isBrowserLeg(r.legId)); },
            known() { return this.call.calls[this.callSessionId] || this.view; },
            extItem() { return extOf(this.known, this.callSessionId); },
            extPath() { return callPath(); },
            // a phone's width: the call in the compact layout, full screen; the side panel has the same layout
            phone() { return ((this.$q && this.$q.screen && this.$q.screen.width) || root.innerWidth || 0) < 600; },
            compactLayout() { return this.panel || this.phone || this.float; },
            fullScreen() { return this.phone && !this.panel && this.inThis; },
            // the call's E2EE label (moqui.chat.e2eeLabel's call states, Comms-Messaging §6.2)
            label() { return callLabel(this.known); },
            // the user is in this call on another device (its socket open there): Move to this device, not Join
            elsewhereLive() { return this.elsewhereLegs.length > 0; },
            elsewhereLegs() { return moqui.call.legsElsewhere(this.known); },
            // the user is in it without this page (one loaded again too): Leave is here, as the bar of such a call is not
            canLeave() { return moqui.call.inWithoutThis(this.known); },
            hereTooText() { return hereTooText(); },
            hasVideo() { return !!(this.call.localStream && this.call.localStream.getVideoTracks().length) && !this.call.cameraOff; },
            // the others who put the call on hold (call waiting on their side)
            heldBy() {
                const v = this.known;
                return v ? (v.participants || []).filter((p) => p.userId !== moqui.call.me && p.onHold && p.identity !== "phone").map((p) => p.displayName) : [];
            },
            promptText() {
                const p = this.call.videoPrompt;
                if (!p) return "";
                return p.on ? fillIn(t("{name} turned on video"), { name: p.name }) : fillIn(t("{name} turned off video"), { name: p.name });
            },
            canPip() { return !!root.documentPictureInPicture; },
            isHost() {
                const me = moqui.call.me;
                const v = this.known;
                return !!v && (v.participants || []).some((p) => p.userId === me && p.role === "host");
            },
            canJoin() { const v = this.known; return !!v && v.status !== "ended"; },
            // the desktop client's server out of reach: a call needs it (never on the web)
            offline() { return !!(moqui.connection && moqui.connection.offline); },
            // an app window of the desktop client: its main window owns the calls (and holds the crypto device of an
            // encrypted one), so the call is opened there
            keysInShell() { return moqui.call.inAppWindow(); },
            openInShellLabel() { return t("Open in the app's Calls"); },
            inShellText() {
                return this.e2ee ? t("This call is end-to-end encrypted, and this app keeps its keys in the main window.")
                    : t("This app takes calls in its main window.");
            },
            offlineText() { return moqui.call.offlineText(); },
            stateText() {
                const v = this.known;
                if (!v) return "";
                if (v.status === "ended") return t("The call has ended");
                if (v.myLegStatus === "offered") return t("Ringing for you");
                return v.status === "ringing" ? t("Ringing") : t("In progress");
            },
            audioInputs() { return this.devices.filter((d) => d.kind === "audioinput"); },
            videoInputs() { return this.devices.filter((d) => d.kind === "videoinput"); },
            // every tile: me, each other leg's camera, and each screen share
            tiles() {
                const me = this.call.localStream;
                const list = [{ key: "me", name: t("You"), stream: me && me.getVideoTracks().length && !this.call.cameraOff ? me : null, mirror: true,
                    muted: this.call.muted, hand: this.call.hand, reaction: this.call.myReaction, isMe: true }];
                for (const r of this.remotes) {
                    list.push({ key: r.legId, legId: r.legId, name: r.name, own: call.isOwnLeg(r.legId), heard: call.volumeOf(r.legId) > 0, stream: r.stream && r.stream.getVideoTracks().length && !r.cameraOff ? r.stream : null,
                        muted: r.muted, hand: r.hand, reaction: r.reaction, audioOnly: r.audioOnly && !this.phoneLegs.has(r.legId),
                        phone: this.phoneLegs.has(r.legId), speaking: this.call.speaker === r.legId, agent: moqui.call.isAgentLeg(r.legId) });
                }
                return list;
            },
            mainTile() {
                if (this.call.layout !== "speaker") return null;
                return this.tiles.find((tile) => tile.screen) || this.tiles.find((tile) => tile.speaking) || this.tiles.find((tile) => !tile.isMe && !tile.own) || this.tiles.find((tile) => !tile.isMe) || this.tiles[0];
            },
            stripTiles() { return this.mainTile ? this.tiles.filter((tile) => tile !== this.mainTile) : this.tiles; },
            gridStyle() {
                const n = this.stripTiles.length;
                if (this.mainTile) return "display:grid;gap:8px;grid-template-columns:repeat(" + Math.max(1, Math.min(n, 6)) + ",1fr)";
                const cols = n <= 1 ? 1 : n <= 4 ? 2 : n <= 9 ? 3 : 4;
                return "display:grid;gap:8px;grid-template-columns:repeat(" + cols + ",1fr)";
            },
            canShare() { return !!(root.navigator && root.navigator.mediaDevices && root.navigator.mediaDevices.getDisplayMedia); },
            raisedCount() { return this.remotes.filter((r) => r.hand).length + (this.call.hand ? 1 : 0); },
            // guests in the lobby of a call link's meeting, for those in the call to let in
            waiting() { const v = this.known; return v && this.has("admitGuest") ? (v.participants || []).filter((p) => p.admission === "waiting") : []; },
            reactions() { return ["👍", "👏", "😂", "❤️", "🎉", "🙋"]; },
            // live captions (W6): the last lines of the last ten seconds, and the notice of who hears the audio
            captionLines() { return this.call.captions.lines.filter((line) => this.now - line.at < 10000); },
            captionNotice() { return captionNotice(this.call.captions); },
            elapsed() { return this.now && elapsedText(this.call.startedAt); },
            // recording (W5): the policy and the call's recording, this leg's notice
            rec() { return this.call.recordingOf[this.callSessionId] || null; },
            recording() { return this.rec ? this.rec.recording : null; },
            recordingText() { return recordingText(this.recording); },
            canRecord() { return !!(this.rec && this.rec.enabled && this.rec.canRecord && this.inThis) && this.has("startRecording"); },
            needsAck() { const r = this.rec; return !!(r && r.recording && r.recording.ackRequired && !(r.myConsent && r.myConsent.acknowledged)); },
            withdrawn() { const r = this.rec; return !!(r && r.recording && r.myConsent && r.myConsent.withdrawn); },
            // a phone call (V1): its phone legs are audio only, and the keypad sends tones to them
            phoneLegs() {
                const v = this.known;
                return new Set(v ? (v.participants || []).filter((p) => p.identity === "phone").flatMap((p) => (p.legs || []).map((leg) => leg.callLegId)) : []);
            },
            hasPhone() { return this.phoneLegs.size > 0 && this.has("sendDtmf"); },
            keys() { return ["1", "2", "3", "4", "5", "6", "7", "8", "9", "*", "0", "#"]; },
            // W8: the call's media encryption, apart from the room's message encryption
            e2ee() { return !!(this.known && this.known.e2ee); },
            encryptionTip() {
                return this.e2ee ? t("Only the people in the call can hear and see it: each one's media is encrypted in their browser with keys the server never has. No recording, captions, phones or guests.")
                    : t("Encrypted between each browser and the server, which forwards it (and can record or caption it). The encryption of the room's messages is separate.");
            },
            // a browser that cannot encrypt call media cannot join an encrypted call
            e2eeUnsupported() { return this.e2ee && !(moqui.callKeys && moqui.callKeys.supported()); },
            e2eeNotice() { const n = this.call.e2eeNotice; return n && (!n.callSessionId || n.callSessionId === this.callSessionId) ? n.message : ""; },
            callKeys() { return moqui.callKeys ? moqui.callKeys.state : null; }
        },
        watch: {
            // another call on the same screen (the phone's Answer of the next call while this one shows): its own answer,
            // once; answered stayed true from the call before, and the phone's next Answer joined nothing
            callSessionId() {
                this.answered = false;
                if (this.listenOnly) { this.video = false; this.stopPreview(); }
                this.load();
            },
            // out of the call from here: its lobby, with no device turned on
            inThis(on) {
                if (on || !call.left.has(this.callSessionId)) return;
                this.video = false;
                this.load();
            },
            // the call over while its lobby shows: the preview's camera and microphone go off with it
            "known.status"(status) { if (status === "ended") this.stopPreview(); },
            // the desktop client's connection back: the call as it is now
            offline(off) { if (!off) this.load(); }
        },
        mounted() {
            this.load();
            this.timer = setInterval(() => (this.now = Date.now()), 1000);
            this.screenToken = moqui.call.screenToken();
            if (this.callSessionId) moqui.call.hostCallState(this.callSessionId, "screen", this.screenToken);
        },
        beforeUnmount() {
            if (this.callSessionId) moqui.call.hostCallState(this.callSessionId, "offScreen", this.screenToken);
            // an answer that comes later turns no camera or microphone on
            this.isGone = true;
            clearInterval(this.timer);
            this.stopPreview();
        },
        methods: {
            t,
            load() {
                if (!this.callSessionId) return;
                // the call this load is for: a late answer of the call before (a leave's load as the next call's screen
                // opens) is dropped, or it would take the next call's Answer and tell the app that call was left
                const asked = this.callSessionId;
                this.loading = true;
                moqui.call.request("callState", { callSessionId: asked }, "GET").then((json) => {
                    if (this.callSessionId !== asked || this.isGone) return;
                    this.view = json.call || null;
                    this.loading = false;
                    // answered on the mobile app's call screen (answer=true, and the host's one answer for it): answered and
                    // joined here, once; a call this page cannot take (an encrypted one this WebView cannot, offline, not
                    // ringing for this account) stays unanswered and the app is told, so it does not wait for it
                    const query = (this.$root && this.$root.currentParameters) || {};
                    if (String(query.answer) === "true" && !this.answered) {
                        this.answered = true;
                        // with the camera or not as answered: this screen may have shown a call answered the other way
                        this.video = String(query.video) !== "false";
                        const id = this.callSessionId;
                        moqui.call.takeHostAnswer(id).then((taken) => {
                            if (!taken) return;
                            // the screen moved on to another call meanwhile: its view is that call's, so this one is not
                            // answered from it, and the app is told at once rather than waiting for a join
                            if (this.callSessionId !== id) { moqui.call.hostCallState(id, "left"); return; }
                            const v = this.view;
                            if (v && v.myLegStatus === "offered" && !this.e2eeUnsupported && !this.offline && !this.keysInShell) {
                                // call waiting answered on the phone: the call this page is in goes on hold first
                                const current = moqui.call.state.current;
                                const answering = current && current !== id ? moqui.call.holdAndAnswer(id, this.video) : moqui.call.answer(id, this.video);
                                answering.then((json) => {
                                    if (!json || !json.callLegId) moqui.call.hostCallState(id, "left");
                                    this.load();
                                }, () => moqui.call.hostCallState(id, "left"));
                            } else {
                                moqui.call.hostCallState(id, "left");
                            }
                        });
                    }
                    if (this.view && this.view.status !== "ended") moqui.call.loadRecording(this.callSessionId);
                    if (this.view && this.view.kind === "phone") this.video = false;
                    if (this.view && !this.inThis && this.view.status !== "ended" && !this.keysInShell) this.startPreview();
                    if (this.view && this.inThis) moqui.call.loadCaptions(this.callSessionId);
                }, () => { if (this.callSessionId === asked) this.loading = false; });
            },
            listDevices() {
                const media = root.navigator && root.navigator.mediaDevices;
                if (media && media.enumerateDevices) media.enumerateDevices().then((list) => (this.devices = list), () => null);
            },
            startPreview() {
                if (this.preview || this.previewAsking || this.inThis) return;
                // a preview of nothing, until the user turns the camera on or picks a device
                if ((this.listenOnly || call.left.has(this.callSessionId)) && !this.video) { this.preview = new root.MediaStream(); return; }
                const asking = (this.previewAsking = {});
                (this.listenOnly ? moqui.call.getCamera() : moqui.call.getMedia(this.video && !this.call.settings.cameraOff)).then((stream) => {
                    // the screen left, another device picked or the call over while the browser asked: not this preview's any more
                    const late = this.previewAsking !== asking;
                    if (!late) this.previewAsking = null;
                    if (late || !stream || this.inThis || (this.known && this.known.status === "ended")) { moqui.call.stopStream(stream); return; }
                    this.preview = stream;
                    this.listDevices();
                    this.startMeter(stream);
                });
            },
            stopPreview(keep) {
                this.previewAsking = null;
                if (this.meter) { cancelAnimationFrame(this.meter.frame); try { this.meter.ctx.close(); } catch (e) { /* closed */ } this.meter = null; }
                if (this.preview && !keep) this.preview.getTracks().forEach((tr) => tr.stop());
                this.preview = null;
            },
            startMeter(stream) {
                const Ctx = root.AudioContext || root.webkitAudioContext;
                if (!Ctx || !stream.getAudioTracks().length) return;
                const ctx = new Ctx();
                const analyser = ctx.createAnalyser();
                ctx.createMediaStreamSource(stream).connect(analyser);
                const data = new Uint8Array(analyser.fftSize);
                const tick = () => {
                    analyser.getByteTimeDomainData(data);
                    let peak = 0;
                    for (const v of data) peak = Math.max(peak, Math.abs(v - 128));
                    this.level = Math.min(1, peak / 64);
                    this.meter.frame = requestAnimationFrame(tick);
                };
                this.meter = { ctx, frame: requestAnimationFrame(tick) };
            },
            pick(changes) {
                moqui.call.saveSettings(changes);
                if (this.video || Object.keys(changes).length) call.left.delete(this.callSessionId);
                this.stopPreview();
                this.startPreview();
            },
            // how the lobby's choices join, with the stream of its preview
            joinOptions() {
                const stream = this.preview;
                this.stopPreview(true);
                return { video: this.video, listenOnly: this.listenOnly, stream: stream && stream.getTracks().length ? stream : null };
            },
            join() {
                const v = this.known, options = this.joinOptions();
                const start = v && v.myLegStatus === "offered" ? moqui.call.answer(this.callSessionId, this.video, options)
                    // a page that says no tab joins with the user's leg; for one that does the server knows which is its own
                    : v && v.myLegStatus === "answered" && v.myLegId && !moqui.tab ? moqui.call.join(this.callSessionId, v.myLegId, options)
                    : moqui.call.joinCall(this.callSessionId, options);
                start.then(() => this.load());
            },
            leave() { moqui.call.leave().then(() => this.load()); },
            leaveElsewhere() { moqui.call.leaveElsewhere(this.known).then(() => this.load()); },
            moveLabel,
            moveHere(leg) {
                moqui.call.moveHere(this.callSessionId, Object.assign(this.joinOptions(), leg ? { fromLegId: leg.callLegId } : {})).then(() => this.load());
            },
            // whether the screen this call goes through can do that (moqui.call.join's without)
            has(name) { return moqui.call.has(name, this.callSessionId); },
            joinHereToo() {
                this.stopPreview();
                moqui.call.joinHereToo(this.callSessionId).then(() => this.load());
            },
            // the sound of the user's own other tab, on and off
            hearTab(tile) { moqui.call.setVolume(tile.legId, tile.heard ? 0 : 1); },
            // the rows of the people: one a person, or one for each tab of who is in the call with two
            peopleRows(view) {
                return (view.participants || []).flatMap((p) => {
                    const legs = (p.legs || []).filter((leg) => leg.status === "answered" && leg.type === "web");
                    if (legs.length < 2) return [{ key: p.callParticipantId, p, leg: legs[0] || null, first: true, name: p.displayName }];
                    return legs.map((leg, i) => ({ key: leg.callLegId, p, leg, first: i === 0,
                        name: leg.callLegId === this.call.legId ? p.displayName + " · " + t("this tab") : moqui.call.nameOf(leg.callLegId) }));
                });
            },
            openInShell() { moqui.call.openInShell(moqui.call.callUrl(this.callSessionId)); },
            recAction(name) { moqui.call.recordingAction(this.callSessionId, name); },
            // the save dialog's requests go to the call screen's transitions (transcriptOptions, saveTranscript)
            transcriptRequest(name, params, method) { return moqui.call.request(name, params, method); },
            dtmf(key) { moqui.call.request("sendDtmf", { callSessionId: this.callSessionId, digits: key }); },
            endForAll() { moqui.call.endForAll().then(() => this.load()); },
            tileStyle(tile) {
                const ring = tile.speaking ? ";box-shadow:0 0 0 3px var(--q-positive)" : "";
                return "position:relative;background:#000;border-radius:8px;overflow:hidden;" + (this.mainTile === tile ? "height:100%" : "aspect-ratio:16/9") + ring;
            },
            admit(p, yes) {
                moqui.call.request(yes ? "admitGuest" : "denyGuest", { callSessionId: this.callSessionId, callParticipantId: p.callParticipantId })
                    .then(() => this.load());
            },
            remove(p) {
                moqui.call.request("removeParticipant", { callSessionId: this.callSessionId, callParticipantId: p.callParticipantId })
                    .then(() => this.load());
            },
            // Assist in calls (D39): a host switches a signed-in member on or off as one who may ask Assist
            canDirectAssist(p) {
                return this.isHost && this.has("setAssistDirector") && this.call.captions.assist && p.role === "member" && p.identity === "local" && !!p.userId &&
                    !p.agent && p.admission === "admitted";
            },
            toggleDirector(p) {
                moqui.call.setAssistDirector(this.callSessionId, p.callParticipantId, !p.assistDirector).then(() => this.load());
            },
            // W8: a participant's key state on the roster: this page's own key, or whether their keys came and decrypt
            keyText({ p, leg }) {
                if (!this.e2ee || !p.inCall || !this.inThis || !moqui.callKeys) return "";
                if (leg ? leg.callLegId === this.call.legId : p.userId === moqui.call.me) return this.callKeys.kid != null ? t("your key") + " " + (this.callKeys.epoch || 0) : t("making your key");
                if (!leg) return "";
                if (!leg.deviceId) return t("no encryption device");
                const st = moqui.callKeys.legState(leg.callLegId);
                const k = this.callKeys.keys[leg.callLegId];
                const verified = k && k.verified ? t("verified device") : t("unverified device");
                return st === "keys" ? t("keys received") + " · " + verified : st === "failing" ? t("frames do not decrypt") : t("waiting for keys");
            },
            handOf({ p, leg }) {
                if (leg && (p.legs || []).filter((l) => l.status === "answered" && l.type === "web").length > 1) {
                    return leg.callLegId === this.call.legId ? this.call.hand : !!(this.call.remotes[leg.callLegId] && this.call.remotes[leg.callLegId].hand);
                }
                if (p.userId === moqui.call.me) return this.call.hand;
                return (p.legs || []).some((leg) => this.call.remotes[leg.callLegId] && this.call.remotes[leg.callLegId].hand);
            }
        },
        template:
            '<div class="m-call column no-wrap" data-call-keys :class="fullScreen ? \'m-call-full\' : float ? \'m-call-float\' : \'q-gutter-sm\'" :style="fullScreen ? \'position:fixed;inset:0;z-index:2500;background:#111;color:#fff;padding:8px;overflow:auto\' : \'\'">' +
            '<div v-if="!(inThis && compactLayout)" class="row items-center"><q-btn v-if="panel" flat round dense icon="sym_o_close" class="q-mr-xs" :aria-label="t(\'Close the panel\')" @click="moquiCall().closePanel()"></q-btn><div class="text-h6 q-mr-md">{{moquiCall().titleOf(known)}}</div>' +
            '<q-chip dense square :color="known && known.status === \'ended\' ? \'grey-6\' : \'positive\'" text-color="white">{{stateText}}</q-chip>' +
            '<q-chip v-if="recording" dense square :color="recording.state === \'recording\' ? \'negative\' : \'warning\'" text-color="white" icon="sym_o_fiber_manual_record" class="m-call-recording">{{recordingText}}</q-chip>' +
            '<q-chip v-if="known && known.encryptionMode" dense square :class="e2ee ? \'m-call-encryption m-call-e2ee m-tonal text-positive\' : \'m-call-encryption m-tonal\'" :icon="label.icon" :data-e2ee="label.state">{{label.short}}<q-tooltip max-width="320px">{{label.banner}} {{encryptionTip}}</q-tooltip></q-chip>' +
            '<span v-if="inThis" class="text-caption q-ml-sm">{{elapsed}}</span><q-space></q-space>' +
            '<m-call-network v-if="inThis"></m-call-network>' +
            '<q-btn v-if="inThis" flat round dense icon="sym_o_picture_in_picture_alt" class="q-ml-xs m-call-pip" :aria-label="t(\'Picture in picture\')" @click="moquiCall().openPip()"><q-tooltip>{{canPip ? t(\'Picture in picture\') : t(\'A small call window\')}}</q-tooltip></q-btn></div>' +
            // the other side turned their video on or off (voice to video and back): a prompt, not a new call
            '<q-banner v-if="inThis && call.videoPrompt" dense rounded class="m-tonal m-call-video-prompt"><template v-slot:avatar><q-icon :name="call.videoPrompt.on ? \'sym_o_videocam\' : \'sym_o_videocam_off\'"></q-icon></template>{{promptText}}' +
            '<template v-slot:action><q-btn flat no-caps color="primary" :label="call.videoPrompt.on ? t(\'Turn on my video\') : t(\'Turn off my video\')" @click="moquiCall().answerPrompt(true)"></q-btn>' +
            '<q-btn flat no-caps :label="t(\'Not now\')" @click="moquiCall().answerPrompt(false)"></q-btn></template></q-banner>' +
            '<q-banner v-if="inThis && heldBy.length" dense rounded class="m-tonal text-warning m-call-held-by"><template v-slot:avatar><q-icon name="sym_o_phone_paused"></q-icon></template>{{heldBy.join(\', \')}} {{t(\'put the call on hold\')}}</q-banner>' +
            '<q-banner v-if="call.error && inThis" dense rounded class="m-tonal text-warning">{{call.error}}</q-banner>' +
            '<q-banner v-if="offline && !inThis" dense rounded class="m-tonal text-warning m-call-offline"><template v-slot:avatar><q-icon name="sym_o_cloud_off"></q-icon></template>' +
            '{{offlineText}}</q-banner>' +
            // the desktop client's app window: an encrypted call is its main window's, with the crypto device
            '<q-banner v-if="keysInShell && !inThis && canJoin" dense rounded class="m-tonal m-call-in-shell"><template v-slot:avatar><q-icon name="sym_o_lock"></q-icon></template>' +
            '{{inShellText}}' +
            '<template v-slot:action><q-btn flat no-caps color="primary" icon="sym_o_open_in_new" :label="openInShellLabel" @click="openInShell"></q-btn></template></q-banner>' +
            '<q-banner v-if="!keysInShell && (e2eeNotice || (e2eeUnsupported && !inThis && canJoin))" dense rounded class="m-tonal text-negative m-call-e2ee-notice"><template v-slot:avatar><q-icon name="sym_o_lock"></q-icon></template>' +
            '{{e2eeNotice || t(\'This call is end-to-end encrypted, and this browser cannot encrypt call media (it has no RTCRtpScriptTransform). Join it from a current Chrome, Edge, Firefox or Safari.\')}}</q-banner>' +
            '<q-banner v-if="inThis && e2ee && callKeys && callKeys.error" dense rounded class="m-tonal text-warning">{{callKeys.error}}</q-banner>' +
            // C7 hardening: the roster has a device of a participant this browser has not verified (WebrootCallKeys.js unverified)
            '<q-banner v-if="inThis && e2ee && callKeys && callKeys.unverified && callKeys.unverified.length" dense rounded class="m-tonal text-warning m-call-unverified"><template v-slot:avatar><q-icon name="sym_o_gpp_maybe"></q-icon></template>' +
            '{{t(\'Not verified: a device in this call gets its keys though you have not verified it. Verify it in Settings, My devices, if you do not know it:\')}} {{callKeys.unverified.map((u) => ((known && known.participants || []).find((p) => p.userId === u.userId) || {}).displayName || u.userId).join(\', \')}}</q-banner>' +
            '<m-call-context v-if="known && known.kind === \'phone\'" :call-session-id="callSessionId"></m-call-context>' +
            '<q-banner v-if="recording && inThis" dense rounded class="m-tonal m-call-recording-notice"><template v-slot:avatar><q-icon name="sym_o_fiber_manual_record" color="negative"></q-icon></template>' +
            '{{withdrawn ? t(\'You withdrew your consent: the recording is paused while you are in the call.\') : needsAck ? t(\'This call is being recorded. The recording waits until everyone in the call acknowledges.\') : t(\'This call is being recorded. Staying in the call is consent.\')}}' +
            '<template v-slot:action><q-btn v-if="needsAck || withdrawn" flat no-caps color="primary" :label="withdrawn ? t(\'Consent again\') : t(\'Acknowledge\')" @click="recAction(\'ackRecording\')"></q-btn>' +
            '<q-btn v-if="!withdrawn" flat no-caps color="negative" :label="t(\'Withdraw consent\')" @click="recAction(\'withdrawRecording\')"></q-btn></template></q-banner>' +
            '<q-banner v-if="rec && rec.failed && inThis" dense rounded class="m-tonal text-warning">{{t(\'The recording stopped: the recorder failed. The call goes on.\')}}</q-banner>' +
            transcriptBanner("inThis") +
            '<q-banner v-for="p in (inThis || isHost) ? waiting : []" :key="\'w\' + p.callParticipantId" dense rounded class="m-tonal">' +
            '<template v-slot:avatar><q-icon name="sym_o_person_add"></q-icon></template>{{p.displayName}} {{t(\'is waiting to join\')}}' +
            '<template v-slot:action><q-btn flat no-caps color="positive" :label="t(\'Let in\')" @click="admit(p, true)"></q-btn>' +
            '<q-btn flat no-caps color="negative" :label="t(\'Turn away\')" @click="admit(p, false)"></q-btn></template></q-banner>' +
            '<div v-if="!known && !loading && !offline" class="m-muted">{{t(\'Call not found\')}}</div>' +
            // an ended call's live transcript, saved by a host while its rows are kept (plans/archive/Machine-Learning.md §2.9, D20)
            '<q-banner v-if="known && known.status === \'ended\' && known.transcriptSavable" dense rounded class="m-tonal m-call-transcript-ended"><template v-slot:avatar><q-icon name="sym_o_description" color="primary"></q-icon></template>' +
            '{{t(\'A transcript of this call was kept for its hosts. Save it to Knowledge or your Files before it expires.\')}}' +
            '<template v-slot:action><q-btn flat no-caps color="primary" icon="sym_o_save" class="m-call-transcript-save-ended" :label="t(\'Save the transcript\')" @click="transcriptSave = true"></q-btn></template></q-banner>' +
            '<m-transcript-save v-if="known && known.status === \'ended\' && known.transcriptSavable" v-model="transcriptSave" :source="{callSessionId: callSessionId}" :request="transcriptRequest"></m-transcript-save>' +
            // the lobby
            '<div v-if="known && !inThis && canJoin && !keysInShell" class="row q-col-gutter-md">' +
            '<div :class="compactLayout ? \'col-12\' : \'col-12 col-md-7\'"><div style="background:#000;aspect-ratio:16/9;border-radius:8px;overflow:hidden">' +
            '<m-call-video v-if="preview && preview.getVideoTracks().length" :stream="preview" muted mirror style="width:100%;height:100%;object-fit:cover"></m-call-video>' +
            '<div v-else class="fit flex flex-center text-white">{{preview ? t(\'Camera off\') : t(\'No camera or no permission for it\')}}</div></div>' +
            '<q-linear-progress :value="level" class="q-mt-xs" color="positive" :aria-label="t(\'Microphone level\')"></q-linear-progress></div>' +
            '<div class="column q-gutter-sm" :class="compactLayout ? \'col-12\' : \'col-12 col-md-5\'">' +
            '<q-select dense outlined emit-value map-options :label="t(\'Microphone\')" :options="audioInputs.map(d => ({value: d.deviceId, label: d.label || t(\'Microphone\')}))" :model-value="call.settings.audioIn" @update:model-value="v => pick({audioIn: v})"></q-select>' +
            '<q-select dense outlined emit-value map-options :label="t(\'Camera\')" :options="videoInputs.map(d => ({value: d.deviceId, label: d.label || t(\'Camera\')}))" :model-value="call.settings.videoIn" @update:model-value="v => pick({videoIn: v})"></q-select>' +
            '<q-toggle v-model="video" :label="t(\'Join with video\')" @update:model-value="pick({})"></q-toggle>' +
            '<q-btn v-for="(leg, i) in elsewhereLegs" :key="leg.callLegId" unelevated color="primary" icon="sym_o_devices" class="m-call-move" :disable="e2eeUnsupported || offline" :label="moveLabel(elsewhereLegs, i)" @click="moveHere(leg)"></q-btn>' +
            '<q-btn v-if="elsewhereLive" outline color="primary" icon="sym_o_add_call" class="m-call-here-too" :disable="e2eeUnsupported || offline" :label="t(\'Join here too\')" @click="joinHereToo"></q-btn>' +
            '<div v-if="elsewhereLive" class="text-caption m-muted">{{t(\'You are in this call in another tab or on another device.\')}} {{hereTooText}}</div>' +
            '<q-btn v-else unelevated color="primary" icon="sym_o_call" :disable="e2eeUnsupported || offline" :label="known.myLegStatus === \'offered\' ? t(\'Answer\') : t(\'Join\')" @click="join"></q-btn>' +
            '<q-btn v-if="canLeave" flat color="negative" icon="sym_o_call_end" class="m-call-leave-elsewhere" :label="t(\'Leave\')" @click="leaveElsewhere"></q-btn>' +
            '<m-ext-actions as="buttons" slot="call-actions" :path="extPath" :item="extItem"></m-ext-actions></div></div>' +
            '<m-call-presentation v-if="inThis && !compactLayout" :view="known"></m-call-presentation>' +
            '<m-call-presenter v-if="inThis && known" :view="known"></m-call-presenter>' +
            // in the call, a phone's width or the side panel: the compact call screen
            '<m-call-compact v-if="inThis && compactLayout && known" :view="known" :panel="panel || float" :float="float" :label="label"></m-call-compact>' +
            // the call view: the grid, or the speaker (or a screen share) large over a strip of the rest
            '<div v-if="inThis && !compactLayout && mainTile && !(moquiCall().shareKind(call.stage.kind) && call.stage.callLegId !== call.legId)" style="height:60vh" class="q-mb-sm">' +
            '<div v-for="tile in [mainTile]" :key="\'main\' + tile.key" class="fit">' + '<div class="m-call-tile" :style="tileStyle(tile)">' +
            '<m-call-video v-if="tile.stream" :stream="tile.stream" muted :mirror="!!tile.mirror" :style="tile.screen ? \'width:100%;height:100%;object-fit:contain\' : \'width:100%;height:100%;object-fit:cover\'"></m-call-video>' +
            '<m-call-agent-face v-else-if="tile.agent && call.agentFaceVersion" :leg-id="tile.legId" :name="tile.name" :version="call.agentFaceVersion" class="fit"></m-call-agent-face>' +
            '<div v-else class="fit flex flex-center text-white text-subtitle1"><q-icon v-if="tile.phone" name="sym_o_call" class="q-mr-xs"></q-icon>{{tile.name}}</div>' +
            '<div v-if="tile.reaction" class="absolute-center text-h3">{{tile.reaction}}</div>' +
            '<q-chip v-if="tile.audioOnly" dense square class="absolute-top-right q-ma-xs" color="grey-9" text-color="white" icon="sym_o_signal_cellular_alt_1_bar">{{t(\'Audio only: low bandwidth\')}}</q-chip>' +
            HEAR +
            '<div class="absolute-bottom-left q-pa-xs text-white text-caption">{{tile.name}}<q-icon v-if="tile.muted" name="sym_o_mic_off" class="q-ml-xs"></q-icon>' +
            '<q-icon v-if="tile.hand" name="sym_o_back_hand" color="warning" class="q-ml-xs"></q-icon></div></div>' + '</div></div>' +
            '<div v-if="inThis && !compactLayout" :style="gridStyle">' +
            '<div v-for="tile in stripTiles" :key="tile.key">' + '<div class="m-call-tile" :style="tileStyle(tile)">' +
            '<m-call-video v-if="tile.stream" :stream="tile.stream" muted :mirror="!!tile.mirror" :style="tile.screen ? \'width:100%;height:100%;object-fit:contain\' : \'width:100%;height:100%;object-fit:cover\'"></m-call-video>' +
            '<m-call-agent-face v-else-if="tile.agent && call.agentFaceVersion" :leg-id="tile.legId" :name="tile.name" :version="call.agentFaceVersion" class="fit"></m-call-agent-face>' +
            '<div v-else class="fit flex flex-center text-white text-subtitle1"><q-icon v-if="tile.phone" name="sym_o_call" class="q-mr-xs"></q-icon>{{tile.name}}</div>' +
            '<div v-if="tile.reaction" class="absolute-center text-h3">{{tile.reaction}}</div>' +
            '<q-chip v-if="tile.audioOnly" dense square class="absolute-top-right q-ma-xs" color="grey-9" text-color="white" icon="sym_o_signal_cellular_alt_1_bar">{{t(\'Audio only: low bandwidth\')}}</q-chip>' +
            HEAR +
            '<div class="absolute-bottom-left q-pa-xs text-white text-caption">{{tile.name}}<q-icon v-if="tile.muted" name="sym_o_mic_off" class="q-ml-xs"></q-icon>' +
            '<q-icon v-if="tile.hand" name="sym_o_back_hand" color="warning" class="q-ml-xs"></q-icon></div></div>' + '</div></div>' +
            '<div v-if="inThis && !compactLayout && !remotes.length" class="m-muted">{{call.phase === \'connected\' ? t(\'Waiting for the others\') : t(\'Connecting\')}}</div>' +
            // the captions: the notice while they are on, why they are unavailable, and each speaker's last lines
            captionsBox("inThis && !compactLayout", "captionLines") +
            // the bottom bar
            '<div v-if="inThis && !compactLayout" class="row justify-center q-gutter-sm q-mt-sm">' +
            '<q-btn v-if="!call.settings.pushToTalk" round unelevated :color="call.muted ? \'negative\' : \'grey-8\'" :icon="call.muted ? \'sym_o_mic_off\' : \'sym_o_mic\'" :aria-label="t(\'Mute\')" @click="moquiCall().toggleMute()"><q-tooltip>{{call.muted ? t(\'Unmute\') : t(\'Mute\')}}</q-tooltip></q-btn>' +
            '<q-btn v-else round unelevated :color="call.talking ? \'positive\' : \'grey-8\'" :icon="call.talking ? \'sym_o_mic\' : \'sym_o_mic_off\'" class="m-call-talk" :aria-label="t(\'Hold to talk\')" :aria-pressed="call.talking ? \'true\' : \'false\'" @pointerdown.stop="moquiCall().talkDown()" @pointerup="moquiCall().talkUp()" @pointercancel="moquiCall().talkUp()" @pointerleave="moquiCall().talkUp()" @contextmenu.prevent @click.stop><q-tooltip>{{call.talkHint ? t(\'You are speaking: hold Space or this button to talk\') : t(\'Hold to talk (Space)\')}}</q-tooltip><q-badge v-if="call.talkHint" floating color="warning" rounded class="m-call-talk-hint"></q-badge></q-btn>' +
            '<q-btn round unelevated :color="hasVideo ? \'grey-8\' : \'negative\'" :icon="hasVideo ? \'sym_o_videocam\' : \'sym_o_videocam_off\'" class="m-call-video-toggle" :aria-label="hasVideo ? t(\'Turn off video\') : t(\'Turn on video\')" @click="moquiCall().toggleVideo()"><q-tooltip>{{hasVideo ? t(\'Turn off video\') : t(\'Turn on video\')}}</q-tooltip></q-btn>' +
            '<q-btn round unelevated :color="call.hand ? \'warning\' : \'grey-8\'" icon="sym_o_back_hand" :aria-label="t(\'Raise your hand\')" @click="moquiCall().toggleHand()"><q-tooltip>{{call.hand ? t(\'Lower your hand\') : t(\'Raise your hand\')}}</q-tooltip></q-btn>' +
            '<q-btn v-if="has(\'startCaptions\') && (call.captions.allowed || call.captions.on)" round unelevated :color="call.captions.on ? \'primary\' : \'grey-8\'" icon="sym_o_closed_caption" :aria-label="call.captions.on ? t(\'Turn off captions\') : t(\'Turn on captions\')" @click="moquiCall().toggleCaptions()"><q-tooltip>{{call.captions.on ? t(\'Turn off captions\') : t(\'Turn on captions\')}}</q-tooltip></q-btn>' +
            '<q-btn v-if="isHost && has(\'startCallAssist\') && (call.captions.assistAllowed || call.captions.assist)" round unelevated :color="call.captions.assist ? \'primary\' : \'grey-8\'" icon="sym_o_assistant" :aria-label="call.captions.assist ? t(\'Stop Assist listening\') : t(\'Let Assist listen\')" @click="call.captions.assist || !call.captions.assistLiveAllowed ? moquiCall().toggleAssist() : null"><q-tooltip>{{call.captions.assist ? t(\'Stop Assist listening\') : t(\'Let Assist listen: you, and the members you choose, ask it by name\')}}</q-tooltip>' +
            '<q-menu v-if="!call.captions.assist && call.captions.assistLiveAllowed"><q-list class="m-call-assist-how"><q-item clickable v-close-popup @click="moquiCall().toggleAssist()"><q-item-section><q-item-label>{{t(\'Answer when called by name\')}}</q-item-label><q-item-label caption>{{t(\'Each request begins with the name\')}}</q-item-label></q-item-section></q-item>' +
            '<q-item clickable v-close-popup class="m-call-assist-live" @click="moquiCall().toggleAssist(true)"><q-item-section><q-item-label>{{t(\'Talk with who calls it\')}}</q-item-label><q-item-label caption>{{t(\'After the name it goes on listening to that person until they are quiet\')}}</q-item-label></q-item-section></q-item></q-list></q-menu></q-btn>' +
            '<q-btn v-if="isHost && has(\'setAssistLook\') && call.captions.assist" round unelevated :color="call.captions.assistLook ? \'primary\' : \'grey-8\'" :icon="call.captions.assistLook ? \'sym_o_visibility\' : \'sym_o_visibility_off\'" class="m-call-assist-look" :aria-label="t(\'Let Assist look at shared screens\')" :aria-pressed="call.captions.assistLook ? \'true\' : \'false\'" @click="moquiCall().toggleAssistLook()"><q-tooltip max-width="20rem">{{call.captions.assistLook ? t(\'Stop Assist looking at shared screens\') : t(\'Let Assist look at a shared screen when someone asks it about what is shown: one picture each time, never a watch. Who shares can turn it off.\')}}</q-tooltip></q-btn>' +
            '<q-btn v-if="isHost && has(\'setAssistWatch\') && call.captions.assist && call.captions.assistLive && (call.captions.assistWatchAllowed || call.captions.assistWatch)" round unelevated :color="call.captions.assistWatch ? \'primary\' : \'grey-8\'" icon="sym_o_smart_display" class="m-call-assist-watch" :aria-label="t(\'Let Assist watch\')" :aria-pressed="call.captions.assistWatch ? \'true\' : \'false\'" @click="moquiCall().toggleAssistWatch()"><q-tooltip max-width="20rem">{{call.captions.assistWatch ? t(\'Stop Assist watching\') : t(\'Let Assist watch while it talks with someone: the shared screen, else the camera of who speaks. Everyone is told, and each person can refuse.\')}}</q-tooltip></q-btn>' +
            // a kept transcript (plans/archive/Machine-Learning.md §2.9): a host keeps one, and saves it where they
            // pick
            '<q-btn v-if="isHost && has(\'startCallTranscript\') && (call.captions.transcriptAllowed || call.captions.transcript)" round unelevated :color="call.captions.transcript ? \'primary\' : \'grey-8\'" icon="sym_o_description" class="m-call-transcript" :aria-label="t(\'Transcript\')"><q-tooltip>{{t(\'Transcript\')}}</q-tooltip><q-menu><div class="column q-pa-sm" style="min-width:240px">' +
            '<q-toggle :model-value="!!call.captions.transcript" :label="t(\'Keep a transcript\')" class="m-call-transcript-keep" @update:model-value="moquiCall().toggleTranscript()"></q-toggle>' +
            '<div class="text-caption m-muted q-mb-xs">{{t(\'Everyone in the call is told the hosts keep it.\')}}</div>' +
            '<q-btn v-if="has(\'saveTranscript\')" flat no-caps align="left" icon="sym_o_save" :label="t(\'Save the transcript\')" v-close-popup @click="transcriptSave = true"></q-btn></div></q-menu></q-btn>' +
            '<m-transcript-save v-if="isHost && has(\'saveTranscript\')" v-model="transcriptSave" :source="{callSessionId: callSessionId}" :request="transcriptRequest"></m-transcript-save>' +
            '<q-btn round unelevated color="grey-8" icon="sym_o_add_reaction" :aria-label="t(\'React\')"><q-menu><div class="row q-pa-xs">' +
            '<q-btn v-for="emoji in reactions" :key="emoji" flat dense size="lg" v-close-popup @click="moquiCall().sendReaction(emoji)">{{emoji}}</q-btn></div></q-menu></q-btn>' +
            '<q-btn round unelevated color="grey-8" :icon="call.layout === \'speaker\' ? \'sym_o_grid_view\' : \'sym_o_person\'" :aria-label="call.layout === \'speaker\' ? t(\'Grid view\') : t(\'Speaker view\')" @click="moquiCall().setLayout(call.layout === \'speaker\' ? \'grid\' : \'speaker\')"><q-tooltip>{{call.layout === \'speaker\' ? t(\'Grid view\') : t(\'Speaker view\')}}</q-tooltip></q-btn>' +
            '<q-btn round unelevated color="grey-8" icon="sym_o_group" :aria-label="t(\'Participants\')" @click="call.participantsOpen = !call.participantsOpen"><q-badge v-if="raisedCount" color="warning" floating>{{raisedCount}}</q-badge><q-tooltip>{{t(\'Participants\')}}</q-tooltip></q-btn>' +
            '<q-btn v-if="canRecord && !recording" round unelevated color="grey-8" icon="sym_o_radio_button_checked" :aria-label="t(\'Record\')" @click="recAction(\'startRecording\')"><q-tooltip>{{t(\'Record the call\')}}</q-tooltip></q-btn>' +
            '<q-btn v-if="canRecord && recording" round unelevated color="negative" icon="sym_o_radio_button_checked" :aria-label="t(\'Recording\')"><q-tooltip>{{recordingText}}</q-tooltip><q-menu><div class="column q-pa-xs">' +
            '<q-btn v-if="recording.state === \'recording\'" flat no-caps align="left" icon="sym_o_pause" :label="t(\'Pause recording\')" v-close-popup @click="recAction(\'pauseRecording\')"></q-btn>' +
            '<q-btn v-if="recording.state === \'paused\' && recording.pauseReason === \'user\'" flat no-caps align="left" icon="sym_o_play_arrow" :label="t(\'Resume recording\')" v-close-popup @click="recAction(\'resumeRecording\')"></q-btn>' +
            '<q-btn flat no-caps align="left" color="negative" icon="sym_o_stop" :label="t(\'Stop recording\')" v-close-popup @click="recAction(\'stopRecording\')"></q-btn></div></q-menu></q-btn>' +
            '<q-btn v-if="hasPhone" round unelevated color="grey-8" icon="sym_o_dialpad" :aria-label="t(\'Keypad\')"><q-tooltip>{{t(\'Keypad\')}}</q-tooltip><q-menu>' +
            '<div class="q-pa-sm" style="display:grid;grid-template-columns:repeat(3,48px);gap:4px"><q-btn v-for="key in keys" :key="key" outline dense size="lg" @click="dtmf(key)">{{key}}</q-btn></div></q-menu></q-btn>' +
            '<m-call-actions v-if="inThis && known && known.status !== \'ended\'" :view="known"></m-call-actions>' +
            '<q-btn round unelevated color="negative" icon="sym_o_call_end" :aria-label="t(\'Leave\')" @click="leave"><q-tooltip>{{t(\'Leave\')}}</q-tooltip></q-btn>' +
            '<q-btn v-if="isHost && has(\'endCall\') && known && known.kind !== \'direct\'" flat no-caps color="negative" :label="t(\'End for everyone\')" @click="endForAll"></q-btn>' +
            '<m-ext-actions v-if="known" slot="call-actions" :path="extPath" :item="extItem"></m-ext-actions></div>' +
            // the participants: who is in it, who is ringing, raised hands
            '<q-list v-if="inThis && !compactLayout && call.participantsOpen && known" bordered separator dense class="rounded-borders q-mt-sm">' +
            '<q-item v-for="{p, name, first, key, leg} in peopleRows(known)" :key="key"><q-item-section avatar><m-avatar :name="p.displayName" :user-id="p.userId || undefined" size="28px"></m-avatar></q-item-section>' +
            '<q-item-section><q-item-label>{{name}}<span v-if="p.role === \'host\'" class="text-caption m-muted"> · {{t(\'host\')}}</span></q-item-label>' +
            '<q-item-label caption>{{p.inCall ? t(\'In the call\') : p.ringing ? t(\'Ringing\') : t(\'Not in the call\')}}<span v-if="keyText({p, leg})" class="m-call-key-state"> · <q-icon name="sym_o_key" size="14px"></q-icon> {{keyText({p, leg})}}</span></q-item-label></q-item-section>' +
            '<q-item-section side class="row no-wrap items-center"><q-icon v-if="handOf({p, leg})" name="sym_o_back_hand" color="warning"></q-icon>' +
            '<q-btn v-if="first && canDirectAssist(p)" flat dense round size="sm" icon="sym_o_record_voice_over" :color="p.assistDirector ? \'primary\' : \'grey-6\'" :aria-pressed="p.assistDirector ? \'true\' : \'false\'" :aria-label="t(\'May ask Assist\')" @click="toggleDirector(p)"><q-tooltip>{{p.assistDirector ? t(\'May ask Assist: click to stop\') : t(\'Let them ask Assist\')}}</q-tooltip></q-btn>' +
            '<q-btn v-if="first && isHost && has(\'removeParticipant\') && p.userId !== moquiCallMe() && p.admission === \'admitted\'" flat dense round size="sm" icon="sym_o_person_remove" :aria-label="t(\'Remove from the call\')" @click="remove(p)"><q-tooltip>{{t(\'Remove from the call\')}}</q-tooltip></q-btn>' +
            '</q-item-section></q-item></q-list>' +
            "</div>"
    };
    // The call screen in its compact layout (plans/archive/Comms-Messaging.md §8.3 item 2): full screen on a phone, the same in the
    // side panel of a desktop. Voice: the other person's big avatar; video: their video large and the self view in a
    // corner; a screen share takes the stage. The controls: mute, speaker (where the browser chooses its output), video
    // on and off (voice to video and back, item 3), flip, add people, hang up; picture-in-picture and the rest in the
    // header and its menu.
    components["m-call-compact"] = {
        name: "mCallCompact",
        props: { view: Object, panel: Boolean, float: Boolean, label: Object },
        data() { return { call: state, now: Date.now(), timer: null }; },
        computed: {
            others() { return (this.view.participants || []).filter((p) => p.userId !== moqui.call.me); },
            title() { return moqui.call.titleOf(this.view); },
            extActions() { return !!moqui.ext && !moqui.call.guest; },
            extItem() { return extOf(this.view, this.view.callSessionId); },
            extPath() { return callPath(); },
            remotes() { return Object.values(this.call.remotes).filter((r) => !call.isScreenLeg(r.legId) && !call.isBrowserLeg(r.legId)); },
            // the user's own other tabs after the others
            seen() {
                const list = this.remotes.filter((r) => r.stream && r.stream.getVideoTracks().length && !r.cameraOff), own = (r) => (call.isOwnLeg(r.legId) ? 1 : 0);
                return list.sort((a, b) => own(a) - own(b));
            },
            ownTabs() { return this.remotes.filter((r) => call.isOwnLeg(r.legId)).map((r) => ({ legId: r.legId, name: r.name, heard: call.volumeOf(r.legId) > 0 })); },
            // the stage: a screen share, else the speaker's video, else anyone's
            main() {
                const shared = this.remotes.find((r) => r.screen);
                if (shared) return { key: shared.legId + ":screen", stream: shared.screen, name: shared.name, screen: true };
                const r = this.seen.find((x) => x.legId === this.call.speaker) || this.seen[0];
                return r ? { key: r.legId, stream: r.stream, name: r.name } : null;
            },
            // the others with video beside the stage (a group call)
            strip() { return this.seen.filter((r) => !this.main || r.legId !== this.main.key); },
            person() { return this.others.find((p) => p.inCall) || this.others[0] || { displayName: t("Call") }; },
            // the person's voice agent leg (docs/interfaces/Call-Agent.md): the app's agent face shows in place of the avatar
            personAgentLeg() {
                const legs = (this.person.legs || []).filter((l) => l.type === "agent" && l.status === "answered");
                return legs.length ? legs[legs.length - 1].callLegId : null;
            },
            hasVideo() { return !!(this.call.localStream && this.call.localStream.getVideoTracks().length) && !this.call.cameraOff; },
            selfVideo() { return this.hasVideo ? this.call.localStream : null; },
            statusText() {
                if (this.call.phase === "reconnecting") return t("Reconnecting…");
                if (!this.remotes.length) return this.view.status === "ringing" ? t("Ringing…") : this.call.phase === "connected" ? t("Waiting for the others") : t("Connecting");
                return this.now && elapsedText(this.call.startedAt);
            },
            canOutput() { return !this.hostRoutes.length && moqui.call.canChooseOutput(); },
            // the mobile app's routes through Telecom (§8.3 item 5): earpiece, speaker, wired, bluetooth
            hostRoutes() { return this.call.hostAudio ? moqui.call.hostRoutes() : []; },
            routeIcon() {
                const route = this.call.hostAudio && this.call.hostAudio.route;
                return route === "speaker" ? "sym_o_volume_up" : route === "bluetooth" ? "sym_o_bluetooth_audio" : route === "wired" ? "sym_o_headphones" : "sym_o_phone_in_talk";
            },
            canFlip() {
                const coarse = !!(root.matchMedia && root.matchMedia("(pointer: coarse)").matches);
                return this.hasVideo && (this.call.cameras.length > 1 || coarse);
            },
            canPip() { return !!root.documentPictureInPicture; },
            // a phone call (V1): the keypad sends tones to its phone legs
            hasPhone() { return this.has("sendDtmf") && (this.view.participants || []).some((p) => p.identity === "phone"); },
            keys() { return ["1", "2", "3", "4", "5", "6", "7", "8", "9", "*", "0", "#"]; },
            captionLines() { return this.call.captions.lines.filter((line) => this.now - line.at < 10000); },
            captionNotice() { return captionNotice(this.call.captions); },
            isHost() { return (this.view.participants || []).some((p) => p.userId && p.userId === moqui.call.me && p.role === "host"); }
        },
        mounted() { this.timer = setInterval(() => (this.now = Date.now()), 1000); },
        beforeUnmount() { clearInterval(this.timer); },
        methods: {
            t,
            has(name) { return moqui.call.has(name, this.view.callSessionId); },
            hearTab(tab) { moqui.call.setVolume(tab.legId, tab.heard ? 0 : 1); },
            addPeople() { const actions = this.$refs.actions; if (actions && actions.open) actions.open("add"); },
            dtmf(key) { moqui.call.request("sendDtmf", { callSessionId: this.view.callSessionId, digits: key }); },
            outputLabel(d, i) { return d.label || t("Speaker") + " " + (i + 1); },
            routeLabel(route) {
                return { earpiece: t("Phone"), speaker: t("Speaker"), wired: t("Headphones"), bluetooth: t("Bluetooth") }[route] || route;
            }
        },
        template:
            '<div class="m-call-compact column no-wrap" :class="{\'is-float\': float}" data-call-keys :style="float ? \'\' : panel ? \'min-height:calc(100vh - 140px - var(--m-foot, 0px))\' : \'min-height:calc(100vh - 16px - var(--m-foot, 0px))\'">' +
            '<div v-show="!call.hostPip" class="row items-center no-wrap q-mb-xs">' +
            '<q-btn flat round dense :icon="panel ? \'sym_o_open_in_full\' : \'sym_o_keyboard_arrow_down\'" class="m-call-minimize" :aria-label="panel ? t(\'Open the call full size\') : t(\'Minimize the call\')" @click="panel ? moquiCall().open(view.callSessionId) : moquiCall().minimize()">' +
            '<q-tooltip>{{panel ? t(\'Open the call full size\') : t(\'Minimize the call\')}}</q-tooltip></q-btn>' +
            '<div class="col q-ml-xs" style="min-width:0"><div class="text-subtitle1 text-weight-medium ellipsis">{{title}}</div>' +
            '<div class="text-caption ellipsis m-call-status">{{statusText}}</div></div>' +
            '<m-call-network></m-call-network>' +
            '<q-btn flat round dense icon="sym_o_picture_in_picture_alt" class="m-call-pip" :aria-label="t(\'Picture in picture\')" @click="moquiCall().openPip()"><q-tooltip>{{canPip ? t(\'Picture in picture\') : t(\'A small call window\')}}</q-tooltip></q-btn>' +
            '<m-call-actions v-if="view.status !== \'ended\'" ref="actions" :view="view"></m-call-actions>' +
            '<q-btn v-if="panel" flat round dense icon="sym_o_close" :aria-label="t(\'Close the panel\')" @click="moquiCall().closePanel()"><q-tooltip>{{t(\'Close the panel\')}}</q-tooltip></q-btn></div>' +
            // the call on hold (call waiting): on a phone the call covers the dock, so its banner is here too
            '<q-banner v-if="call.held && !call.hostPip" dense rounded class="m-tonal q-mb-xs m-call-held-here"><template v-slot:avatar><q-icon name="sym_o_phone_paused" color="warning"></q-icon></template>' +
            '{{t(\'On hold\')}}: {{call.held.name || t(\'Call\')}}' +
            '<template v-slot:action><q-btn flat no-caps color="primary" :label="t(\'Swap\')" @click="moquiCall().resume()"></q-btn>' +
            '<q-btn flat no-caps color="negative" :label="t(\'Leave\')" @click="moquiCall().leaveHeld()"></q-btn></template></q-banner>' +
            // the call's E2EE label
            '<div v-show="!call.hostPip" class="row q-mb-xs"><q-chip dense square :icon="label.icon" class="m-call-encryption m-tonal" :class="label.lock ? \'m-call-e2ee text-positive\' : \'\'" :data-e2ee="label.state">{{label.short}}<q-tooltip max-width="320px">{{label.banner}}</q-tooltip></q-chip></div>' +
            '<m-call-presentation :view="view" :folded="float"></m-call-presentation>' +
            // the stage
            '<div v-if="call.stage.kind !== \'board\' && !(moquiCall().shareKind(call.stage.kind) && call.stage.callLegId !== call.legId)" class="col relative-position m-call-stage" :style="{minHeight: float ? \'96px\' : \'240px\'}" style="background:#000;border-radius:12px;overflow:hidden">' +
            '<div v-if="main" :key="main.key" class="m-call-tile absolute-full"><m-call-video :stream="main.stream" muted :style="main.screen ? \'width:100%;height:100%;object-fit:contain\' : \'width:100%;height:100%;object-fit:cover\'"></m-call-video>' +
            '<div class="absolute-bottom-left q-pa-sm text-white text-caption">{{main.name}}</div></div>' +
            '<div v-else class="absolute-full column flex-center text-white m-call-voice">' +
            '<m-call-agent-face v-if="personAgentLeg && call.agentFaceVersion" :leg-id="personAgentLeg" :user-id="person.userId || undefined" :name="person.displayName" :version="call.agentFaceVersion" style="width:min(86vw,52vh);height:min(86vw,52vh);border-radius:16px;overflow:hidden"></m-call-agent-face>' +
            '<m-avatar v-else :name="person.displayName" :user-id="person.userId || undefined" size="120px"></m-avatar>' +
            '<div class="text-h6 q-mt-md text-center q-px-md">{{person.displayName}}</div><div class="text-caption" style="opacity:.8">{{view.video ? t(\'Video call\') : t(\'Voice call\')}}</div></div>' +
            '<div v-if="strip.length" class="absolute-top-left row no-wrap q-gutter-xs q-pa-xs">' +
            '<div v-for="r in strip" :key="r.legId" class="m-call-tile" style="width:72px;height:96px;border-radius:8px;overflow:hidden;background:#222">' +
            '<m-call-video :stream="r.stream" muted style="width:100%;height:100%;object-fit:cover"></m-call-video></div></div>' +
            '<div v-for="r in remotes.filter((x) => x.reaction)" :key="\'r\' + r.legId" class="absolute-center text-h3">{{r.reaction}}</div>' +
            '<div v-if="selfVideo" class="absolute-bottom-right q-ma-sm m-call-self" style="width:96px;height:128px;border-radius:8px;overflow:hidden;background:#222;box-shadow:0 2px 8px rgba(0,0,0,.5)">' +
            '<m-call-video :stream="selfVideo" muted mirror style="width:100%;height:100%;object-fit:cover"></m-call-video></div></div>' +
            captionsBox("true", "captionLines") +
            // the controls
            '<div v-show="!call.hostPip" class="row justify-center items-center no-wrap q-gutter-sm q-py-sm m-call-controls">' +
            '<q-btn v-if="!call.settings.pushToTalk" round unelevated :color="call.muted ? \'negative\' : \'grey-8\'" :icon="call.muted ? \'sym_o_mic_off\' : \'sym_o_mic\'" :aria-label="call.muted ? t(\'Unmute\') : t(\'Mute\')" @click="moquiCall().toggleMute()"><q-tooltip>{{call.muted ? t(\'Unmute\') : t(\'Mute\')}}</q-tooltip></q-btn>' +
            '<q-btn v-else round unelevated :color="call.talking ? \'positive\' : \'grey-8\'" :icon="call.talking ? \'sym_o_mic\' : \'sym_o_mic_off\'" class="m-call-talk" :aria-label="t(\'Hold to talk\')" :aria-pressed="call.talking ? \'true\' : \'false\'" @pointerdown.stop="moquiCall().talkDown()" @pointerup="moquiCall().talkUp()" @pointercancel="moquiCall().talkUp()" @pointerleave="moquiCall().talkUp()" @contextmenu.prevent @click.stop><q-tooltip>{{call.talkHint ? t(\'You are speaking: hold Space or this button to talk\') : t(\'Hold to talk (Space)\')}}</q-tooltip><q-badge v-if="call.talkHint" floating color="warning" rounded class="m-call-talk-hint"></q-badge></q-btn>' +
            '<q-btn v-if="hostRoutes.length" round unelevated :color="call.hostAudio.route === \'speaker\' ? \'primary\' : \'grey-8\'" :icon="routeIcon" class="m-call-route" :aria-label="t(\'Audio\')"><q-tooltip>{{t(\'Audio\')}}</q-tooltip><q-menu><q-list dense style="min-width:200px">' +
            '<q-item v-for="r in hostRoutes" :key="r" clickable v-close-popup :active="call.hostAudio.route === r" :data-route="r" @click="moquiCall().chooseHostRoute(r)"><q-item-section>{{routeLabel(r)}}</q-item-section></q-item></q-list></q-menu></q-btn>' +
            '<q-btn v-if="canOutput" round unelevated color="grey-8" icon="sym_o_volume_up" :aria-label="t(\'Speaker\')"><q-tooltip>{{t(\'Speaker\')}}</q-tooltip><q-menu><q-list dense style="min-width:220px">' +
            '<q-item v-for="(d, i) in call.outputs" :key="d.deviceId" clickable v-close-popup :active="(call.settings.audioOut || \'default\') === d.deviceId" @click="moquiCall().chooseOutput(d.deviceId)"><q-item-section>{{outputLabel(d, i)}}</q-item-section></q-item></q-list></q-menu></q-btn>' +
            '<q-btn round unelevated :color="hasVideo ? \'grey-8\' : \'negative\'" :icon="hasVideo ? \'sym_o_videocam\' : \'sym_o_videocam_off\'" class="m-call-video-toggle" :aria-label="hasVideo ? t(\'Turn off video\') : t(\'Turn on video\')" @click="moquiCall().toggleVideo()"><q-tooltip>{{hasVideo ? t(\'Turn off video\') : t(\'Turn on video\')}}</q-tooltip></q-btn>' +
            '<q-btn v-if="canFlip" round unelevated color="grey-8" icon="sym_o_cameraswitch" :aria-label="t(\'Switch camera\')" @click="moquiCall().flipCamera()"><q-tooltip>{{t(\'Switch camera\')}}</q-tooltip></q-btn>' +
            '<q-btn v-if="view.status !== \'ended\' && has(\'addParticipant\')" round unelevated color="grey-8" icon="sym_o_person_add" :aria-label="t(\'Add people\')" @click="addPeople"><q-tooltip>{{t(\'Add people\')}}</q-tooltip></q-btn>' +
            '<q-btn v-if="hasPhone" round unelevated color="grey-8" icon="sym_o_dialpad" :aria-label="t(\'Keypad\')"><q-tooltip>{{t(\'Keypad\')}}</q-tooltip><q-menu>' +
            '<div class="q-pa-sm" style="display:grid;grid-template-columns:repeat(3,48px);gap:4px"><q-btn v-for="key in keys" :key="key" outline dense size="lg" @click="dtmf(key)">{{key}}</q-btn></div></q-menu></q-btn>' +
            '<q-btn round unelevated color="grey-8" icon="sym_o_more_vert" :aria-label="t(\'More\')"><q-menu><q-list dense style="min-width:220px">' +
            '<q-item clickable v-close-popup @click="moquiCall().toggleHand()"><q-item-section avatar><q-icon name="sym_o_back_hand" :color="call.hand ? \'warning\' : undefined"></q-icon></q-item-section><q-item-section>{{call.hand ? t(\'Lower your hand\') : t(\'Raise your hand\')}}</q-item-section></q-item>' +
            '<q-item v-if="has(\'startCaptions\') && (call.captions.allowed || call.captions.on)" clickable v-close-popup @click="moquiCall().toggleCaptions()"><q-item-section avatar><q-icon name="sym_o_closed_caption"></q-icon></q-item-section><q-item-section>{{call.captions.on ? t(\'Turn off captions\') : t(\'Turn on captions\')}}</q-item-section></q-item>' +
            '<q-item v-if="isHost && has(\'startCallAssist\') && (call.captions.assistAllowed || call.captions.assist)" clickable v-close-popup class="m-call-assist" @click="moquiCall().toggleAssist()"><q-item-section avatar><q-icon name="sym_o_assistant" :color="call.captions.assist ? \'primary\' : undefined"></q-icon></q-item-section><q-item-section>{{call.captions.assist ? t(\'Stop Assist listening\') : t(\'Let Assist listen\')}}</q-item-section></q-item>' +
            '<q-item v-if="isHost && has(\'startCallAssist\') && call.captions.assistLiveAllowed && !call.captions.assist" clickable v-close-popup class="m-call-assist-live" @click="moquiCall().toggleAssist(true)"><q-item-section avatar><q-icon name="sym_o_graphic_eq"></q-icon></q-item-section><q-item-section>{{t(\'Let Assist talk with who calls it\')}}</q-item-section></q-item>' +
            '<q-item v-if="isHost && has(\'setAssistLook\') && call.captions.assist" clickable v-close-popup class="m-call-assist-look" @click="moquiCall().toggleAssistLook()"><q-item-section avatar><q-icon :name="call.captions.assistLook ? \'sym_o_visibility\' : \'sym_o_visibility_off\'" :color="call.captions.assistLook ? \'primary\' : undefined"></q-icon></q-item-section><q-item-section>{{call.captions.assistLook ? t(\'Stop Assist looking at shared screens\') : t(\'Let Assist look at shared screens\')}}</q-item-section></q-item>' +
            '<q-item v-if="isHost && has(\'setAssistWatch\') && call.captions.assist && call.captions.assistLive && (call.captions.assistWatchAllowed || call.captions.assistWatch)" clickable v-close-popup class="m-call-assist-watch" @click="moquiCall().toggleAssistWatch()"><q-item-section avatar><q-icon name="sym_o_smart_display" :color="call.captions.assistWatch ? \'primary\' : undefined"></q-icon></q-item-section><q-item-section>{{call.captions.assistWatch ? t(\'Stop Assist watching\') : t(\'Let Assist watch\')}}</q-item-section></q-item>' +
            '<q-item v-for="tab in ownTabs" :key="tab.legId" clickable v-close-popup class="m-call-hear-tab" @click="hearTab(tab)"><q-item-section avatar><q-icon :name="tab.heard ? \'sym_o_volume_up\' : \'sym_o_volume_off\'"></q-icon></q-item-section><q-item-section><q-item-label>{{tab.heard ? t(\'Stop hearing this tab\') : t(\'Hear this tab\')}}</q-item-label><q-item-label caption>{{tab.name}}</q-item-label></q-item-section></q-item>' +
            // what other apps add to a call
            '<m-ext-actions v-if="extActions" slot="call-actions" :path="extPath" :item="extItem"></m-ext-actions>' +
            '<q-item v-if="!panel" clickable v-close-popup @click="moquiCall().minimize()"><q-item-section avatar><q-icon name="sym_o_close_fullscreen"></q-icon></q-item-section><q-item-section>{{t(\'Back to the app\')}}</q-item-section></q-item>' +
            '</q-list></q-menu></q-btn>' +
            '<q-btn round unelevated color="negative" icon="sym_o_call_end" size="lg" :aria-label="t(\'Leave\')" @click="moquiCall().leave()"><q-tooltip>{{t(\'Leave\')}}</q-tooltip></q-btn>' +
            "</div></div>"
    };
    components["m-call-compact"].methods.moquiCall = () => moqui.call;

    // V5: who a phone caller is (the call-context providers, as the user rung): names with their record links, open records
    components["m-call-context"] = {
        name: "mCallContext",
        props: { callSessionId: String, dense: Boolean },
        data() { return { state }; },
        computed: {
            context() { return this.state.contextOf[this.callSessionId] || null; },
            contacts() { return this.context ? (this.context.contactList || []).slice(0, this.dense ? 1 : 5) : []; },
            records() { return this.context && !this.dense ? (this.context.recordList || []).slice(0, 5) : []; }
        },
        methods: { t },
        template:
            '<div v-if="contacts.length || records.length" class="m-call-context">' +
            '<div v-for="c in contacts" :key="c.sourceId + c.url + c.name" class="text-caption">' +
            '<q-icon :name="c.kind === \'organization\' ? \'sym_o_domain\' : \'sym_o_person\'" size="16px" class="q-mr-xs"></q-icon>' +
            '<a v-if="c.url" :href="c.url">{{c.name}}</a><span v-else>{{c.name}}</span><span v-if="c.detail" class="m-muted"> · {{c.detail}}</span></div>' +
            '<div v-for="r in records" :key="r.sourceId + r.url + r.title" class="text-caption">' +
            '<q-icon name="sym_o_assignment" size="16px" class="q-mr-xs"></q-icon><a v-if="r.url" :href="r.url">{{r.title}}</a><span v-else>{{r.title}}</span>' +
            '<span v-if="r.status" class="m-muted"> · {{r.status}}</span></div></div>'
    };

    // V5: hold, transfer (blind or attended, then complete or cancel), add a person or a number, merge another call, make it a
    // meeting; each with the call's revision, so a stale view is refused rather than acting twice
    components["m-call-actions"] = {
        name: "mCallActions",
        props: { view: Object },
        data() {
            return { state, dialog: null, targetType: "user", userId: null, userOptions: [], number: "", queueId: null, queueOptions: [],
                mode: "blind", otherId: null, busy: false };
        },
        computed: {
            phoneParticipants() { return (this.view.participants || []).filter((p) => p.identity === "phone" && p.inCall); },
            host() { return (this.view.participants || []).some((p) => p.userId && p.userId === moqui.call.me && p.role === "host"); },
            // a host adds the Assist presenter (plans/archive/Assist-Presenter.md §2.1): not in an encrypted call, one at a time
            canAddPresenter() { return this.host && !this.view.e2ee && !this.state.presenter && this.has("startPresenter"); },
            hasPhone() { return this.phoneParticipants.length > 0; },
            canTransfer() { return this.hasPhone && !this.view.transfer && this.has("transferCall"); },
            canMerge() { return this.otherCalls.length > 0 && !this.view.e2ee && this.has("mergeCalls"); },
            canMeet() { return this.view.kind !== "meeting" && this.has("toMeeting"); },
            // nothing in the menu is no menu
            hasMore() { return this.canTransfer || this.has("addParticipant") || this.canMerge || this.canMeet || this.canAddPresenter; },
            held() { return this.phoneParticipants.some((p) => p.onHold); },
            myConsult() { const x = this.view.transfer; return x && x.mine && x.status === "consulting" ? x : null; },
            otherCalls() {
                return Object.values(this.state.calls).filter((v) => v.callSessionId !== this.view.callSessionId && v.status === "active" &&
                    v.myLegStatus === "answered").map((v) => ({ value: v.callSessionId,
                    label: (v.participants || []).filter((p) => p.userId !== moqui.call.me).map((p) => p.displayName).join(", ") || t("Call") }));
            },
            canSend() {
                if (this.dialog === "merge") return !!this.otherId;
                if (this.targetType === "user") return !!this.userId;
                if (this.targetType === "number") return !!this.number.trim();
                return !!this.queueId;
            }
        },
        methods: {
            t,
            has(name) { return moqui.call.has(name, this.view.callSessionId); },
            act(name, params) {
                this.busy = true;
                return moqui.call.callAction(name, Object.assign({ callSessionId: this.view.callSessionId, revision: this.view.revision }, params || {}))
                    .then((json) => { this.busy = false; if (!json.reasonCode) this.dialog = null; return json; }, () => (this.busy = false));
            },
            open(kind) {
                this.dialog = kind;
                this.targetType = "user";
                this.userId = null;
                this.number = "";
                this.queueId = null;
                this.otherId = null;
                this.mode = "blind";
                if (kind === "transfer") moqui.call.request("transferTargets", {}, "GET", false, moqui.call.base(this.view.callSessionId)).then((json) => (this.queueOptions = (json.queueList || [])
                    .map((q) => ({ value: q.callQueueId, label: q.name + " (" + q.waitingCount + " " + t("waiting") + ", " + q.agentsAvailable + " " + t("free") + ")" }))));
            },
            searchUsers(term, update) {
                moqui.request(moqui.call.base(this.view.callSessionId) + "/searchUsers", { method: "GET", params: { term: term || "" } })
                    .then((result) => update(() => (this.userOptions = Array.isArray(result.json) ? result.json : [])), () => update(() => null));
            },
            send() {
                if (this.dialog === "merge") return this.act("mergeCalls", { otherCallSessionId: this.otherId });
                const target = this.targetType === "user" ? this.userId : this.targetType === "number" ? this.number.trim() : this.queueId;
                if (this.dialog === "add") {
                    return this.act("addParticipant", this.targetType === "user" ? { userId: target } : { phoneNumber: target });
                }
                return this.act("transferCall", { targetType: this.targetType, targetId: target, mode: this.targetType === "queue" ? "blind" : this.mode });
            },
            hold() { this.act(this.held ? "resumeCall" : "holdCall"); },
            meeting() { this.act("toMeeting"); },
            finish(complete) { moqui.call.callAction(complete ? "completeTransfer" : "cancelTransfer", { callTransferId: this.myConsult.callTransferId }, this.view.callSessionId); }
        },
        template:
            '<span class="m-call-actions">' +
            '<q-btn v-if="hasPhone && has(\'holdCall\')" round unelevated :color="held ? \'warning\' : \'grey-8\'" :icon="held ? \'sym_o_play_arrow\' : \'sym_o_pause\'" :disable="busy"' +
            ' :aria-label="held ? t(\'Resume\') : t(\'Hold\')" @click="hold" class="q-ml-xs"><q-tooltip>{{held ? t(\'Take off hold\') : t(\'Put on hold\')}}</q-tooltip></q-btn>' +
            '<q-btn v-if="hasMore" round unelevated color="grey-8" icon="sym_o_more_horiz" :aria-label="t(\'More call actions\')" class="q-ml-xs"><q-menu><q-list dense style="min-width:220px">' +
            '<q-item v-if="canTransfer" clickable v-close-popup @click="open(\'transfer\')"><q-item-section avatar><q-icon name="sym_o_phone_forwarded"></q-icon></q-item-section><q-item-section>{{t(\'Transfer\')}}</q-item-section></q-item>' +
            '<q-item v-if="has(\'addParticipant\')" clickable v-close-popup @click="open(\'add\')"><q-item-section avatar><q-icon name="sym_o_person_add"></q-icon></q-item-section><q-item-section>{{t(\'Add a participant\')}}</q-item-section></q-item>' +
            '<q-item v-if="canMerge" clickable v-close-popup @click="open(\'merge\')"><q-item-section avatar><q-icon name="sym_o_call_merge"></q-icon></q-item-section><q-item-section>{{t(\'Merge another call\')}}</q-item-section></q-item>' +
            '<q-item v-if="canMeet" clickable v-close-popup @click="meeting"><q-item-section avatar><q-icon name="sym_o_groups"></q-icon></q-item-section><q-item-section>{{t(\'Make it a meeting\')}}</q-item-section></q-item>' +
            '<q-item v-if="canAddPresenter" clickable v-close-popup class="m-call-add-presenter" @click="state.presenterDialog = true"><q-item-section avatar><q-icon name="sym_o_smart_toy"></q-icon></q-item-section><q-item-section>{{t(\'Add Assist presenter\')}}</q-item-section></q-item>' +
            '</q-list></q-menu></q-btn>' +
            '<q-banner v-if="myConsult" dense rounded class="m-tonal q-mt-sm"><template v-slot:avatar><q-icon name="sym_o_phone_forwarded"></q-icon></template>' +
            '{{t(\'Transferring to\')}} {{myConsult.targetName}}: {{t(\'the caller is on hold\')}}' +
            '<template v-slot:action><q-btn flat no-caps color="positive" :label="t(\'Complete transfer\')" @click="finish(true)"></q-btn>' +
            '<q-btn flat no-caps color="negative" :label="t(\'Cancel transfer\')" @click="finish(false)"></q-btn></template></q-banner>' +
            '<q-dialog :model-value="!!dialog" @update:model-value="v => { if (!v) dialog = null }"><q-card style="min-width:360px">' +
            '<q-card-section class="text-h6">{{dialog === \'transfer\' ? t(\'Transfer the call\') : dialog === \'add\' ? t(\'Add a participant\') : t(\'Merge another call into this one\')}}</q-card-section>' +
            '<q-card-section v-if="dialog === \'merge\'"><q-select dense outlined emit-value map-options v-model="otherId" :options="otherCalls" :label="t(\'Call\')"></q-select>' +
            '<div class="text-caption m-muted q-mt-sm">{{t(\'The calls become one meeting.\')}}</div></q-card-section>' +
            '<q-card-section v-else class="q-gutter-sm">' +
            '<q-btn-toggle v-model="targetType" no-caps dense unelevated toggle-color="primary" :options="dialog === \'transfer\' ? [{label: t(\'Person\'), value: \'user\'}, {label: t(\'Number\'), value: \'number\'}, {label: t(\'Queue\'), value: \'queue\'}] : view.e2ee ? [{label: t(\'Person\'), value: \'user\'}] : [{label: t(\'Person\'), value: \'user\'}, {label: t(\'Number\'), value: \'number\'}]"></q-btn-toggle>' +
            '<q-select v-if="targetType === \'user\'" dense outlined use-input emit-value map-options v-model="userId" :options="userOptions" @filter="searchUsers" :label="t(\'Who\')"></q-select>' +
            '<q-input v-if="targetType === \'number\'" dense outlined v-model="number" :label="t(\'Number\')" type="tel"></q-input>' +
            '<q-select v-if="targetType === \'queue\'" dense outlined emit-value map-options v-model="queueId" :options="queueOptions" :label="t(\'Queue\')"></q-select>' +
            '<q-option-group v-if="dialog === \'transfer\' && targetType !== \'queue\'" v-model="mode" inline dense :options="[{label: t(\'Now (blind)\'), value: \'blind\'}, {label: t(\'Talk to them first\'), value: \'attended\'}]"></q-option-group>' +
            '</q-card-section>' +
            '<q-card-actions align="right"><q-btn flat no-caps :label="t(\'Cancel\')" @click="dialog = null"></q-btn>' +
            '<q-btn unelevated no-caps color="primary" :disable="!canSend || busy" :label="dialog === \'transfer\' ? t(\'Transfer\') : dialog === \'add\' ? t(\'Add\') : t(\'Merge\')" @click="send"></q-btn></q-card-actions>' +
            '</q-card></q-dialog></span>'
    };

    components["m-call"].methods.moquiCall = () => moqui.call;
    components["m-call"].methods.moquiCallMe = () => moqui.call.me;
    // The captions notice, as m-call and m-call-guest show it: who hears what people say
    function captionNotice(c) {
        const who = c.provider || t("the configured provider");
        const on = c.local ? t("Captions are on: speech is transcribed on this server") + " (" + who + ")"
            : t("Captions are on: what people say is sent to") + " " + who + " " + t("to be transcribed");
        // Assist listens through the captions (plans/archive/Machine-Learning.md §2.8)
        const listening = c.assist ? ". " + t("Assist is listening: the hosts, and the members they choose, can ask it by name") +
            (c.assistLive ? ". " + t("It then goes on listening to that person until they are quiet") : "") : "";
        // the text kept, when the server keeps it (calls/captions@store, SEC-COM-85)
        if (!c.stored) return on + listening;
        return on + listening + ". " + (Number(c.retentionDays) > 0 ? t("The text is kept for {days} days").replace("{days}", String(c.retentionDays))
            : t("The text is kept"));
    }
    // A kept transcript's notice (plans/archive/Machine-Learning.md §2.9, D7: the recording's), as m-call and
    // m-call-guest show it: who keeps it, whether it waits for everyone's acknowledgement, and this leg's Acknowledge
    // or Withdraw
    function transcriptBanner(shown) {
        return '<q-banner v-if="' + shown + ' && call.captions.transcript" dense rounded class="m-tonal m-call-transcript-notice"><template v-slot:avatar><q-icon name="sym_o_description" color="primary"></q-icon></template>' +
            '{{moquiCall().transcriptText(call.captions)}}' +
            '<template v-slot:action><q-btn v-if="call.captions.transcript.ackRequired && !(call.captions.myTranscript && call.captions.myTranscript.acknowledged) || (call.captions.myTranscript && call.captions.myTranscript.withdrawn)" flat no-caps color="primary" class="m-call-transcript-ack" :label="call.captions.myTranscript && call.captions.myTranscript.withdrawn ? t(\'Consent again\') : t(\'Acknowledge\')" @click="moquiCall().transcriptAction(\'ackTranscript\')"></q-btn>' +
            '<q-btn v-if="!(call.captions.myTranscript && call.captions.myTranscript.withdrawn)" flat no-caps color="negative" class="m-call-transcript-withdraw" :label="t(\'Withdraw consent\')" @click="moquiCall().transcriptAction(\'withdrawTranscript\')"></q-btn></template></q-banner>';
    }
    // The captions box: the notice while they are on, why they are unavailable, and each speaker's last lines
    function captionsBox(shown, lines) {
        return '<div v-if="' + shown + ' && (call.captions.on || call.captions.unavailable || call.looks.length)" class="m-call-captions q-pa-sm rounded-borders" style="background:rgba(0,0,0,.78);color:#fff" aria-live="polite">' +
            '<div v-if="call.captions.on || call.captions.unavailable" class="text-caption" style="opacity:.85"><q-icon name="sym_o_closed_caption" class="q-mr-xs"></q-icon>{{captionNotice}}</div>' +
            // Assist watches: said to all for as long as a host lets it, with one's own switch (a guest is never watched)
            '<div v-if="call.captions.on && call.captions.assistWatch" class="m-call-watch text-caption"><q-icon name="sym_o_smart_display" class="q-mr-xs"></q-icon>{{t(\'Assist may watch: while it talks with someone it sees the shared screen, or the camera of who speaks\')}}' +
            '<strong v-if="call.captions.watched" class="m-call-watched">{{\' \' + (call.captions.watched === \'screen\' ? t(\'It sees your screen now.\') : t(\'It sees your camera now.\'))}}</strong>' +
            '<q-toggle v-if="!moquiCall().guest" dense dark class="m-call-my-watch q-ml-sm" :model-value="call.captions.myWatch" :label="t(\'My camera and what I share too\')" @update:model-value="v => moquiCall().allowWatch(v)"></q-toggle></div>' +
            '<div v-if="call.captions.assistWith" class="m-call-assist-with text-caption"><q-icon name="sym_o_graphic_eq" class="q-mr-xs"></q-icon>{{moquiCall().assistWithText()}}</div>' +
            '<div v-for="one in call.looks" :key="one.id" class="m-call-look text-caption"><q-icon name="sym_o_visibility" class="q-mr-xs"></q-icon>{{moquiCall().lookText(one)}}</div>' +
            '<div v-if="call.captions.unavailable" class="text-caption text-warning"><q-icon name="sym_o_warning" class="q-mr-xs"></q-icon>{{t(\'Captions are unavailable\')}}: {{call.captions.unavailable}}</div>' +
            '<div v-for="line in ' + lines + '" :key="line.key" class="text-body2"><span class="text-weight-bold">{{line.name}}:</span> <span :style="line.gap ? \'opacity:.6\' : \'\'">{{line.text}}</span></div></div>';
    }
    // The save dialog of a transcript (plans/archive/Machine-Learning.md §2.9): a call's live transcript, a recording's or a file's,
    // saved where its owner picks: a page in Knowledge (their private notes space by default) or a Markdown file in their
    // Files (Calls/<date> <room>.md of their personal drive by default), private to them; optionally a summary, decisions
    // and action items by Assist, off by default, and when that model is not local the dialog says where the transcript
    // goes before it is sent. A recording's or a call's copy outlives them, and the dialog says so. source:
    // {callSessionId}, {callRecordingId} or a file's {fileTranscriptId} (its transcript job, done) with its {driveId,
    // path}; request(name, params, method) reaches the screen's transitions (transcriptOptions, saveTranscript).
    components["m-transcript-save"] = {
        name: "mTranscriptSave",
        props: { modelValue: Boolean, source: { type: Object, default: () => ({}) }, request: Function },
        emits: ["update:modelValue", "saved"],
        data() {
            return { options: null, target: "knowledge", pageName: "", filePath: "", summary: false, busy: false, error: "" };
        },
        computed: {
            open: {
                get() { return this.modelValue; },
                set(value) { this.$emit("update:modelValue", value); }
            },
            summaryInfo() { return (this.options && this.options.summary) || { available: false, local: false }; },
            // the host is told before the transcript leaves this organization's servers to be summarized
            summaryAway() { return this.summary && this.summaryInfo.available && !this.summaryInfo.local; },
            targets() {
                const notes = this.options && this.options.notesSpaceName;
                return [{ value: "knowledge", label: notes ? t("A page in Knowledge") + " (" + notes + ")" : t("A page in Knowledge") },
                    { value: "files", label: t("A Markdown file in your Files") }];
            }
        },
        watch: {
            modelValue(open) { if (open) this.load(); }
        },
        methods: {
            t,
            params() {
                const s = this.source || {};
                return { callSessionId: s.callSessionId || null, callRecordingId: s.callRecordingId || null, fileTranscriptId: s.fileTranscriptId || null,
                    driveId: s.driveId || null, path: s.path || null };
            },
            load() {
                this.options = null;
                this.error = "";
                this.summary = false;
                this.request("transcriptOptions", this.params(), "GET").then((json) => {
                    if (json.reasonCode || !json.options) { this.error = json.errors || t("The transcript is not available"); return; }
                    this.options = json.options;
                    this.pageName = json.options.pageName || "";
                    this.filePath = json.options.filePath || "";
                }, () => { this.error = t("The transcript is not available"); });
            },
            save() {
                const params = Object.assign(this.params(), { target: this.target, summary: this.summary ? "true" : "false",
                    summaryNoticeSeen: this.summaryAway ? "true" : "false" });
                if (this.target === "files") params.filePath = this.filePath;
                else params.pageName = this.pageName;
                this.busy = true;
                this.request("saveTranscript", params, "POST").then((json) => {
                    this.busy = false;
                    if (!json.saved) return;
                    const where = json.saved.target === "files" ? t("Saved to your Files") + ": " + json.saved.path
                        : t("Saved to Knowledge") + ": " + json.saved.pagePath;
                    const note = json.saved.summaryError ? [{ type: "warning", message: t("The summary could not be made") + ": " + json.saved.summaryError }] : [];
                    if (moqui.notifyMessages) moqui.notifyMessages([{ type: "success", message: where }].concat(note), []);
                    this.$emit("saved", json.saved);
                    this.open = false;
                }, () => { this.busy = false; });
            }
        },
        template:
            '<q-dialog v-model="open"><q-card class="m-transcript-save" style="min-width:min(480px,92vw)">' +
            '<q-card-section class="text-h6">{{t(\'Save the transcript\')}}</q-card-section>' +
            '<q-card-section v-if="error" class="text-negative">{{error}}</q-card-section>' +
            '<q-card-section v-else-if="!options" class="row justify-center"><q-spinner size="24px"></q-spinner></q-card-section>' +
            '<q-card-section v-else class="column q-gutter-sm">' +
            '<div v-if="options.turnCount === 0" class="text-caption text-warning">{{t(\'Nothing has been transcribed yet: the document has only the call\\\'s details.\')}}</div>' +
            '<q-option-group v-model="target" :options="targets" class="m-transcript-target"></q-option-group>' +
            '<q-input v-if="target === \'knowledge\'" v-model="pageName" outlined dense :label="t(\'Page name\')"></q-input>' +
            '<q-input v-else v-model="filePath" outlined dense :label="t(\'File\')"></q-input>' +
            '<q-checkbox v-model="summary" :disable="!summaryInfo.available" class="m-transcript-summary" :label="t(\'Add a summary, decisions and action items by Assist\')"></q-checkbox>' +
            '<div v-if="!summaryInfo.available" class="text-caption m-muted">{{t(\'No model is set up to summarize.\')}}</div>' +
            '<q-banner v-if="summaryAway" dense rounded class="m-tonal text-warning m-transcript-away"><template v-slot:avatar><q-icon name="sym_o_cloud_upload"></q-icon></template>' +
            '{{t(\'To be summarized, the transcript is sent to {provider}, outside this server.\').replace(\'{provider}\', summaryInfo.providerLabel || t(\'a model\'))}}</q-banner>' +
            '<div class="text-caption m-muted">{{t(\'Only you can see it until you share it from the space or the file.\')}}</div>' +
            '<div v-if="options.outlivesSource" class="text-caption m-muted m-transcript-outlives">{{options.kind === \'recording\' ? t(\'The saved copy is yours: it stays when the recording is deleted.\') : t(\'The saved copy is yours: it stays when the call\\\'s transcript expires.\')}}</div>' +
            '</q-card-section>' +
            '<q-card-actions align="right"><q-btn flat no-caps :label="t(\'Cancel\')" v-close-popup></q-btn>' +
            '<q-btn unelevated no-caps color="primary" :label="t(\'Save\')" :loading="busy" :disable="!options || !!error" @click="save"></q-btn></q-card-actions>' +
            '</q-card></q-dialog>'
    };
    // The page of a call link for a person with no account (basic-comms CallGuest): the link's name, the guest's name, the
    // camera preview, Join or Ask to join, the lobby until someone lets them in, then the call. base is the route's path
    // (/call/<token>): its transitions check the token and take the credential in the body.
    components["m-call-guest"] = {
        name: "mCallGuest",
        props: { base: String, link: { type: Object, default: () => ({}) } },
        data() {
            return { call: state, name: "", phase: "lobby", credential: null, callSessionId: null, callLegId: null, preview: null,
                people: [], poll: null, error: "", busy: false, video: this.link.video !== false,
                // the notice before joining (D-V5): whether the call is being recorded, from the token check, then the lobby's
                lobbyRecording: this.link.recording || null };
        },
        computed: {
            inCall() { return this.call.current && this.call.current === this.callSessionId; },
            remotes() { return Object.values(this.call.remotes).filter((r) => !call.isScreenLeg(r.legId) && !call.isBrowserLeg(r.legId)); },
            // live captions (W6): a guest gets the notice and the lines as every leg does, by its socket
            captionNotice() { return captionNotice(this.call.captions); },
            rec() { return this.callSessionId ? this.call.recordingOf[this.callSessionId] || null : null; },
            recording() {
                if (this.rec && this.rec.recording) return this.rec.recording;
                return this.phase === "lobby" || this.phase === "waiting" ? this.lobbyRecording : null;
            },
            needsAck() { const r = this.rec; return !!(r && r.recording && r.recording.ackRequired && !(r.myConsent && r.myConsent.acknowledged)); },
            withdrawn() { const r = this.rec; return !!(r && r.recording && r.myConsent && r.myConsent.withdrawn); },
            gridStyle() {
                const n = this.remotes.length + 1;
                const cols = n <= 1 ? 1 : n <= 4 ? 2 : n <= 9 ? 3 : 4;
                return "display:grid;gap:8px;grid-template-columns:repeat(" + cols + ",1fr)";
            }
        },
        mounted() {
            try { this.name = (root.localStorage && root.localStorage.getItem("moqui.call.guestName")) || ""; } catch (err) { this.name = ""; }
            this.startPreview();
        },
        beforeUnmount() {
            clearInterval(this.poll);
            this.gone = true;
            if (this.preview && !this.inCall) this.preview.getTracks().forEach((track) => track.stop());
        },
        methods: {
            t,
            post(name, params) {
                return moqui.request(this.base + "/" + name, { method: "POST", params }).then((result) => result.json || {});
            },
            // the guest's own answer to a notice; why one is not taken now is shown
            answer(name) {
                return this.post(name, { credential: this.credential }).then((json) => {
                    if (json.errors && moqui.notifyMessages) moqui.notifyMessages([], json.errors);
                    return json;
                });
            },
            startPreview() {
                call.getMedia(this.video).then((stream) => {
                    // the page left, or the call joined or over, while the browser asked
                    if (this.gone || !["lobby", "waiting"].includes(this.phase)) call.stopStream(stream);
                    else this.preview = stream;
                });
            },
            join() {
                const name = String(this.name || "").trim();
                if (!name || this.busy) return;
                try { if (root.localStorage) root.localStorage.setItem("moqui.call.guestName", name); } catch (err) { /* private window */ }
                this.busy = true;
                this.error = "";
                this.post("joinGuest", { displayName: name }).then((json) => {
                    this.busy = false;
                    if (!json.credential) { this.error = json.errors || t("This link no longer works."); return; }
                    this.credential = json.credential;
                    this.callSessionId = json.callSessionId;
                    this.callLegId = json.callLegId;
                    if (json.admission === "admitted") this.enter();
                    else this.waitInLobby();
                }, () => { this.busy = false; this.error = t("This link no longer works."); });
            },
            waitInLobby() {
                this.phase = "waiting";
                this.poll = setInterval(() => this.checkState(), 2000);
            },
            checkState() {
                this.post("recordingState", { credential: this.credential }).then((json) => call.noteRecording(this.callSessionId, json), () => null);
                this.post("guestState", { credential: this.credential }).then((json) => {
                    this.people = json.people || [];
                    this.lobbyRecording = json.recording || null;
                    if (json.admission === "admitted" && this.phase === "waiting") {
                        clearInterval(this.poll);
                        this.enter();
                    } else if (json.admission !== "waiting" && json.admission !== "admitted" || json.callStatus === "ended") {
                        clearInterval(this.poll);
                        this.phase = json.admission === "denied" ? "denied" : "ended";
                        call.hangUp();
                    }
                }, () => null);
            },
            enter() {
                this.phase = "in";
                const stream = this.preview;
                call.joinAsGuest({ callSessionId: this.callSessionId, callLegId: this.callLegId, credential: this.credential, name:this.name, video: this.video, stream,
                    files:{
                        read:(wikiPageId,filename)=>this.post("boardFile",{credential:this.credential,wikiPageId,filename}),
                        upload:async (wikiPageId,blob,filename)=>{
                            const form=new FormData();
                            form.append("credential",this.credential);form.append("wikiPageId",wikiPageId);form.append("attachmentFile",blob,filename);
                            const response=await moqui.fetchHere(this.base+"/uploadBoardFile",{method:"POST",body:form});
                            if(!response.ok)throw Error(t("Could not attach image"));
                            return response.json();
                        }
                    },
                    iceServers: () => this.post("iceServers", { credential: this.credential }),
                    recording: (name) => this.answer(name),
                    transcript: (name) => this.answer(name) })
                    .catch(() => { this.phase = "ended"; });
                // the names in the call, now and then (a guest hears of no one by push)
                this.poll = setInterval(() => this.checkState(), 5000);
            },
            recAction(name) {
                this.answer(name).then(() => this.post("recordingState", { credential: this.credential }))
                    .then((json) => call.noteRecording(this.callSessionId, json), () => null);
            },
            leave() {
                const credential = this.credential;
                call.send({ rtc: "leave", callSessionId: this.callSessionId, callLegId: this.callLegId });
                call.hangUp();
                clearInterval(this.poll);
                this.phase = "left";
                this.preview = null;
                if (credential) this.post("leaveGuest", { credential }).catch(() => null);
            }
        },
        watch: {
            "call.current"(now) {
                if (!now && this.phase === "in") { this.phase = "ended"; clearInterval(this.poll); }
            }
        },
        template:
            '<div class="m-call-guest column q-gutter-md q-pa-md" style="max-width:1100px;margin:0 auto">' +
            '<div><div class="text-h5">{{link.name || t(\'Call\')}}</div><div v-if="link.ownerName" class="text-caption m-muted">{{t(\'With\')}} {{link.ownerName}}</div></div>' +
            '<q-banner v-if="error" dense rounded class="m-tonal text-negative">{{error}}</q-banner>' +
            '<q-banner v-if="recording" dense rounded class="m-tonal m-call-recording-notice"><template v-slot:avatar><q-icon name="sym_o_fiber_manual_record" :color="recording.state === \'recording\' ? \'negative\' : \'warning\'"></q-icon></template>' +
            '<div class="text-weight-medium">{{moquiRecordingText(recording)}}</div>' +
            '{{phase === \'lobby\' || phase === \'waiting\' ? (recording.ackRequired ? t(\'This call is being recorded. Once you are in, you are asked to acknowledge it.\') : t(\'This call is being recorded. Joining it is consent.\')) : withdrawn ? t(\'You withdrew your consent: the recording is paused while you are in the call.\') : needsAck ? t(\'This call is being recorded. The recording waits until everyone in the call acknowledges.\') : t(\'This call is being recorded. Staying in the call is consent.\')}}' +
            '<template v-if="phase === \'in\'" v-slot:action><q-btn v-if="needsAck || withdrawn" flat no-caps color="primary" :label="withdrawn ? t(\'Consent again\') : t(\'Acknowledge\')" @click="recAction(\'ackRecording\')"></q-btn>' +
            '<q-btn v-if="!withdrawn" flat no-caps color="negative" :label="t(\'Withdraw consent\')" @click="recAction(\'withdrawRecording\')"></q-btn></template></q-banner>' +
            // the lobby: name, preview, join
            '<div v-if="phase === \'lobby\' || phase === \'waiting\'" class="row q-col-gutter-md">' +
            '<div class="col-12 col-md-7"><div style="background:#000;aspect-ratio:16/9;border-radius:8px;overflow:hidden">' +
            '<m-call-video v-if="preview && preview.getVideoTracks().length" :stream="preview" muted mirror style="width:100%;height:100%;object-fit:cover"></m-call-video>' +
            '<div v-else class="fit flex flex-center text-white">{{t(\'No camera or no permission for it\')}}</div></div></div>' +
            '<div class="col-12 col-md-5 column q-gutter-sm">' +
            '<q-input v-model="name" outlined dense maxlength="60" :label="t(\'Your name\')" :disable="phase === \'waiting\'" @keyup.enter="join"></q-input>' +
            '<q-banner v-if="link.encrypted" dense rounded class="m-tonal text-negative"><template v-slot:avatar><q-icon name="sym_o_lock"></q-icon></template>{{t(\'This meeting is end-to-end encrypted: only people with an account can join it. Ask its host for another way in.\')}}</q-banner>' +
            '<q-btn v-if="phase === \'lobby\'" unelevated color="primary" icon="sym_o_call" :loading="busy" :disable="!name.trim() || !!link.encrypted" :label="link.policy === \'link\' ? t(\'Join\') : t(\'Ask to join\')" @click="join"></q-btn>' +
            '<div v-if="phase === \'waiting\'" class="row items-center q-gutter-sm"><q-spinner size="20px"></q-spinner><span>{{t(\'Waiting for someone in the call to let you in\')}}</span></div>' +
            '</div></div>' +
            // the call
            '<m-call-presentation v-if="phase === \'in\'" :view="call.calls[callSessionId]"></m-call-presentation>' +
            '<div v-if="phase === \'in\'">' +
            '<div :style="gridStyle">' +
            '<div style="position:relative;background:#000;aspect-ratio:16/9;border-radius:8px;overflow:hidden">' +
            '<m-call-video v-if="call.localStream && call.localStream.getVideoTracks().length && !call.cameraOff" :stream="call.localStream" muted mirror style="width:100%;height:100%;object-fit:cover"></m-call-video>' +
            '<div v-else class="fit flex flex-center text-white">{{name}}</div>' +
            '<div class="absolute-bottom-left q-pa-xs text-white text-caption">{{name}}</div></div>' +
            '<div v-for="r in remotes" :key="r.legId" style="position:relative;background:#000;aspect-ratio:16/9;border-radius:8px;overflow:hidden">' +
            '<m-call-video v-if="r.stream && r.stream.getVideoTracks().length && !r.cameraOff" :stream="r.stream" muted style="width:100%;height:100%;object-fit:cover"></m-call-video>' +
            '<div v-else class="fit flex flex-center text-white">{{r.name}}</div>' +
            '<m-call-audio :stream="r.stream" :sink-id="call.settings.audioOut"></m-call-audio>' +
            '<m-call-audio :stream="r.screen" :sink-id="call.settings.audioOut"></m-call-audio>' +
            '<div class="absolute-bottom-left q-pa-xs text-white text-caption">{{r.name}}</div></div></div>' +
            '<div class="text-caption m-muted q-mt-xs">{{people.map(p => p.displayName).join(\', \')}}</div>' +
            transcriptBanner("true") +
            captionsBox("true", "call.captions.lines") +
            '<div class="row justify-center q-gutter-sm q-mt-sm">' +
            '<q-btn round unelevated :color="call.muted ? \'negative\' : \'grey-8\'" :icon="call.muted ? \'sym_o_mic_off\' : \'sym_o_mic\'" :aria-label="t(\'Mute\')" @click="moquiCall().toggleMute()"></q-btn>' +
            '<q-btn round unelevated :color="call.cameraOff ? \'negative\' : \'grey-8\'" :icon="call.cameraOff ? \'sym_o_videocam_off\' : \'sym_o_videocam\'" :aria-label="t(\'Camera\')" @click="moquiCall().toggleCamera()"></q-btn>' +
            '<q-btn round unelevated :color="call.hand ? \'warning\' : \'grey-8\'" icon="sym_o_back_hand" :aria-label="t(\'Raise your hand\')" @click="moquiCall().toggleHand()"></q-btn>' +
            '<q-btn round unelevated color="negative" icon="sym_o_call_end" :aria-label="t(\'Leave\')" @click="leave"></q-btn></div></div>' +
            '<div v-if="phase === \'denied\'" class="text-subtitle1">{{t(\'You were not let in to this call.\')}}</div>' +
            '<div v-if="phase === \'ended\'" class="text-subtitle1">{{t(\'The call has ended for you.\')}}</div>' +
            '<div v-if="phase === \'left\'" class="text-subtitle1">{{t(\'You left the call.\')}}</div>' +
            "</div>"
    };
    components["m-call-guest"].methods.moquiCall = () => moqui.call;
    components["m-call-guest"].methods.moquiRecordingText = recordingText;
})(globalThis);
