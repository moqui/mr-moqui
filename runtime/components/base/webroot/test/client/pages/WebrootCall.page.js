// The call store's rules of a call's flow (js/WebrootCall.js; plans/archive/Comms-Messaging.md §8.3 items 1-7, phase 4), in the
// page with no media and no server: where a call shows, the prompt when the other side's video comes or goes, Move to
// this device's choice and its push, and the quick text of a declined call (an encrypted room's sealed, never plain).
const call = moqui.call;
const state = call.state;

// a stand-in for a MediaStream with tracks of these kinds
const stream = (...kinds) => {
    const tracks = kinds.map((kind) => ({ kind, readyState: "live", enabled: true, stop() {} }));
    return { getTracks: () => tracks, getVideoTracks: () => tracks.filter((t) => t.kind === "video"), getAudioTracks: () => tracks.filter((t) => t.kind === "audio") };
};
const reset = () => Object.assign(state, { current: null, legId: null, phase: "idle", remotes: {}, localStream: null, cameraOff: false,
    videoPrompt: null, panel: null, movedAway: null, held: null, calls: {}, ringing: [] });
const view = (id, extra) => Object.assign({ callSessionId: id, status: "active", kind: "direct", video: false, myLegStatus: "answered", myLegId: "L1",
    participants: [{ userId: "ann", displayName: "Ann", legs: [{ callLegId: "L1", status: "answered", live: true }] },
        { userId: "bob", displayName: "Bob", inCall: true, legs: [{ callLegId: "L2", status: "answered", live: true }] }] }, extra || {});
call.me = "ann";

test("DTX applies to Opus in every bundled audio section", () => {
    const audio = (mid, opus, params) => [
        `m=audio 9 UDP/TLS/RTP/SAVPF ${opus} 63`,
        `a=mid:${mid}`,
        `a=rtpmap:${opus} opus/48000/2`,
        `a=fmtp:${opus} ${params}`,
        "a=rtpmap:63 red/48000/2",
        `a=fmtp:63 ${opus}/${opus}`,
    ].join("\r\n") + "\r\n";
    const bundle = "a=group:BUNDLE 0 1\r\n";
    const params = "minptime=10;useinbandfec=1";
    const bundled = bundle + audio(0, 111, params) + audio(1, 111, params);
    const expected = bundle + audio(0, 111, params + ";usedtx=1") + audio(1, 111, params + ";usedtx=1");
    assert.equal(call.withDtx(bundled), expected);
    assert.equal(call.withDtx(expected), expected);

    const video = "m=video 9 UDP/TLS/RTP/SAVPF 111\r\na=rtpmap:111 H264/90000\r\na=fmtp:111 profile-level-id=42e01f\r\n";
    assert.equal(call.withDtx(video + audio(2, 111, params)), video + audio(2, 111, params + ";usedtx=1"));
    assert.equal(call.withDtx(audio(0, 111, params + ";usedtx=0")), audio(0, 111, params + ";usedtx=0"));
});

test("a call's links go to the Comms app of the page's suite, else of none, else to the one of the page's settings", () => {
    const { config, pageSuite } = moqui;
    const roots = [["/qapps/Comms", "work"], ["/qapps/HomeComms", "home"], ["/qapps/BasicComms", ""]].map(([path, suite]) => ({ path, suite }));
    const on = (suite, appRoots) => {
        moqui.pageSuite = suite;
        moqui.config = { calls: { appRoot: "/qapps/Comms", appRoots } };
        return call.appRoot();
    };
    try {
        assert.equal(on("home", roots), "/qapps/HomeComms");
        assert.equal(call.callUrl("C1"), "/qapps/HomeComms/Calls/Call?callSessionId=C1");
        assert.deepEqual(call.appPaths().slice(0, 2), ["/apps/HomeComms", "/apps/Comms"]);
        assert.equal(on("work", roots), "/qapps/Comms");
        assert.equal(on("other", roots), "/qapps/BasicComms");
        assert.equal(on("", roots), "/qapps/Comms");
        assert.equal(on("home", roots.slice(0, 1)), "/qapps/Comms");
        // a server that names one alone
        assert.equal(on("home", undefined), "/qapps/Comms");
    } finally {
        Object.assign(moqui, { config, pageSuite });
    }
});

test("the other person's video coming or going in a call of two is a prompt, not a new call; not on first sight, not their hold, not in a group", async () => {
    const tick = () => new Promise((resolve) => setTimeout(resolve, 20));
    const timing = call.timing;
    call.timing = { settle: 0, promptWait: 0 };
    try {
        reset();
        Object.assign(state, { current: "C1", legId: "L1", phase: "connected" });
        const bob = call.remote("L2");
        bob.name = "Bob";
        // a leg seen first with its video (a late joiner, the other's new leg after a move) is its start: no prompt
        bob.stream = stream("audio", "video");
        call.noteVideo("L2");
        await tick();
        assert.equal(state.videoPrompt, null, "the first sight of a leg");
        bob.cameraOff = true;
        call.noteVideo("L2");
        await tick();
        assert.equal(state.videoPrompt, null, "this page sends no video: nothing to ask when theirs goes");
        bob.cameraOff = false;
        call.noteVideo("L2");
        await tick();
        assert.deepEqual(state.videoPrompt, { legId: "L2", name: "Bob", on: true });
        // this page turns its video on too; Bob turns his off: asked whether to turn ours off
        state.videoPrompt = null;
        state.localStream = stream("audio", "video");
        bob.cameraOff = true;
        call.noteVideo("L2");
        await tick();
        assert.deepEqual(state.videoPrompt, { legId: "L2", name: "Bob", on: false });
        call.answerPrompt(false);
        assert.equal(state.videoPrompt, null, "Not now");
        // Bob's hold sends his camera off: not a choice to answer
        state.calls.C1 = view("C1");
        state.calls.C1.participants[1].onHold = true;
        bob.cameraOff = false;
        call.noteVideo("L2");
        bob.cameraOff = true;
        call.noteVideo("L2");
        await tick();
        assert.equal(state.videoPrompt, null, "the other side's hold");
        // a group call asks nothing
        state.calls.C1.participants[1].onHold = false;
        const cat = call.remote("L3");
        cat.stream = stream("audio");
        bob.cameraOff = false;
        call.noteVideo("L2");
        await tick();
        assert.equal(state.videoPrompt, null, "a group call");
    } finally {
        call.timing = timing;
    }
});

// Found on the Android emulator (Testing-Needed, Comms on a phone): on the phone's full-screen call, a banner (the other
// side's video, the call on hold) pushed the call's stage into a second column off the screen (Quasar's column wraps),
// and its white text showed on a white banner.
test("the full-screen call keeps one column, and its tonal banners are a tint of the dark screen", async () => {
    const js = await (await fetch("/js/WebrootCall.js")).text();
    assert.ok(js.includes("'<div class=\"m-call column no-wrap\" data-call-keys"), "the call's root is a column that does not wrap");
    const css = await (await fetch("/css/WebrootVue.qvt.css")).text();
    assert.ok(/\.m-call-full \.q-banner\.m-tonal\s*\{[^}]*background:rgba\(255,255,255,\.12\)/.test(css), "the full-screen call's tonal banners");
    assert.ok(/\.m-call > \.q-banner[^{]*\{[^}]*flex-shrink:0/.test(css), "a banner keeps its height in the column that does not wrap");
    // in the light theme too: its text colors are the dark theme's (a light theme's warning or negative is about 2:1 on
    // the dark tint), and the compact view (the stage and the hang-up bar) gives up the screen's min-height to the banners
    const full = (css.match(/\.m-call-full\s*\{([^}]*)\}/) || [])[1] || "";
    for (const name of ["--m-warning-text", "--m-negative-text", "--m-positive-text", "--m-link", "--m-text"]) {
        assert.ok(new RegExp(name + ":").test(full), "the full-screen call sets " + name);
    }
    assert.ok(/\.m-call-full > \.m-call-compact\s*\{[^}]*flex:1 1 auto;[^}]*min-height:0 !important/.test(css), "the compact view fits the screen");
});

test("a call shows in the side panel on a desktop's width and on the call screen on a phone's", () => {
    reset();
    const opened = [];
    call.vm = { currentPathList: ["qapps", "BasicComms", "Chat"], currentParameters: {}, setUrl: (url) => opened.push(url) };
    const width = window.innerWidth;
    try {
        Object.defineProperty(window, "innerWidth", { value: 1440, configurable: true });
        call.show("C1");
        assert.equal(state.panel, "C1");
        assert.deepEqual(opened, []);
        call.closePanel();
        assert.equal(state.panel, null);
        Object.defineProperty(window, "innerWidth", { value: 390, configurable: true });
        call.show("C2");
        assert.equal(state.panel, null);
        assert.ok(opened[0].endsWith("/Calls/Call?callSessionId=C2"), opened[0]);
    } finally {
        Object.defineProperty(window, "innerWidth", { value: width, configurable: true });
    }
});

test("off its screen and its panel a call is a window where windows float: Close minimizes it, Leave is on its title bar, Dock shows it, and it goes with the call", () => {
    reset();
    const floats = moqui.floats;
    floats.viewport = () => ({ w: 1200, h: 850, top: 50 });
    floats.measure();
    const dock = moqui.qvtComponents["m-call-dock"];
    let left = 0;
    const self = { call: state, current: view("C1"), leave: () => (left += 1) };
    const sync = (on) => dock.methods.syncFloat.call(self, on);
    const width = window.innerWidth;
    call.vm = { currentPathList: ["qapps", "BasicComms", "Chat"], currentParameters: {}, setUrl: () => {} };
    try {
        Object.defineProperty(window, "innerWidth", { value: 1440, configurable: true });
        Object.assign(state, { current: "C1", legId: "L1", phase: "connected" });
        sync(true);
        const f = floats.find("call", "C1");
        assert.ok(f, "the call's window");
        assert.equal(floats.kinds.call.inReach, false, "never in Assist's reach");
        assert.equal(floats.titleOf(f), "Bob");
        floats.close(f.id);
        assert.ok(floats.get(f.id).minimized, "Close minimizes: the call goes on");
        floats.actionsOf(f).find((action) => action.id === "leave").run();
        assert.equal(left, 1, "Leave");
        floats.dock(f.id);
        assert.equal(state.panel, "C1", "Dock: the side panel at a desktop's width");
        sync(true);
        assert.ok(floats.find("call", "C1"));
        state.current = null;
        sync(false);
        assert.equal(floats.find("call", "C1"), null, "it goes with the call");
    } finally {
        Object.defineProperty(window, "innerWidth", { value: width, configurable: true });
        floats.dockAll(false);
    }
});

test("Move to this device: offered for a call the user is in on another device; the push stops this page's moved leg", () => {
    reset();
    assert.equal(call.legElsewhere(view("C1")), true, "answered, its socket open elsewhere");
    const gone = view("C1");
    gone.participants[0].legs[0].live = false;
    assert.equal(call.legElsewhere(gone), false, "a reload's leg: joined again, not moved");
    state.current = "C1";
    assert.equal(call.legElsewhere(view("C1")), false, "the call this page is in");
    // the leg moved to the other device: this page's media stops, and it says where the call went
    Object.assign(state, { current: "C1", legId: "L1", phase: "connected" });
    call.movedElsewhere("C1", ["L9"]);
    assert.equal(state.current, "C1", "another leg's move is not this page's");
    call.movedElsewhere("C1", ["L1"]);
    assert.equal(state.current, null);
    assert.deepEqual(state.movedAway, { callSessionId: "C1" });
});

// Two tabs of one person are two in a call (join#Call tab), told apart by four digits
const tabs = (id, extra) => view(id, Object.assign({ kind: "group", myLegId: "L7", participants: [
    { userId: "ann", displayName: "Ann", inCall: true, legs: [{ callLegId: "L1", status: "answered", type: "web", live: true, tab: "a3f2" },
        { callLegId: "L7", status: "answered", type: "web", live: true, tab: "9b7e" }] },
    { userId: "bob", displayName: "Bob", inCall: true, legs: [{ callLegId: "L2", status: "answered", type: "web", live: true, tab: "c1d2" },
        { callLegId: "L3", status: "answered", type: "web", live: true, tab: "d4e5" },
        { callLegId: "S3", status: "answered", type: "screen", screenOfLegId: "L3" }] }] }, extra || {}));

test("a person in a call with two tabs has the tab with their name; the user's own other is told as theirs and not heard until asked", () => {
    reset();
    const dock = moqui.qvtComponents["m-call"], tile = (legId) => dock.computed.tiles.call({ call: state, remotes: Object.values(state.remotes), phoneLegs: new Set() }).find((one) => one.legId === legId);
    Object.assign(state, { current: "T1", legId: "L1", phase: "connected", calls: { T1: view("T1") } });
    try {
        call.remote("L2");
        assert.equal(tile("L2").name, "Bob");
        call.remember(tabs("T1"));
        for (const id of ["L3", "L7"]) call.remote(id);
        assert.deepEqual(["L2", "L3", "L7", "S3"].map((id) => call.nameOf(id)), ["Bob · c1d2", "Bob · d4e5", "Your tab 9b7e", "Bob · d4e5"]);
        assert.equal(tile("L2").name, "Bob · c1d2", "who was there by one name has the other now");
        // the sound of the own other tab, and of nobody else, is off until it is turned on; each tab has a volume of its own
        assert.deepEqual(["L2", "L3", "L7"].map((id) => call.volumeOf(id)), [1, 1, 0]);
        assert.deepEqual([tile("L7").own, tile("L7").heard, tile("L3").own], [true, false, false]);
        dock.methods.hearTab(tile("L7"));
        call.setVolume("L3", 0.3);
        assert.deepEqual(["L2", "L3", "L7"].map((id) => call.volumeOf(id)), [1, 0.3, 1]);
        // the compact call (a phone, the side panel) has its sound in the menu, and shows the others before it
        const compact = moqui.qvtComponents["m-call-compact"], own = () => compact.computed.ownTabs.call({ remotes: Object.values(state.remotes) });
        assert.deepEqual(own(), [{ legId: "L7", name: "Your tab 9b7e", heard: true }]);
        compact.methods.hearTab(own()[0]);
        assert.equal(call.volumeOf("L7"), 0);
        for (const id of ["L7", "L2"]) state.remotes[id].stream = stream("video");
        assert.deepEqual(compact.computed.seen.call({ remotes: [state.remotes.L7, state.remotes.L2] }).map((r) => r.legId), ["L2", "L7"]);
        // one tab of Bob's gone: what was set for it holds for the one there
        const one = tabs("T1");
        one.participants[1].legs = [{ callLegId: "L3", status: "left", type: "web" }, { callLegId: "L4", status: "answered", type: "web" }];
        call.remember(one);
        assert.deepEqual([call.nameOf("L4"), call.volumeOf("L4")], ["Bob", 0.3]);
        // the own other tab was turned up and is gone: another one is not heard for that, but where the first moved to it is
        call.setVolume("L7", 1);
        const next = tabs("T1");
        Object.assign(next.participants[0].legs[1], { status: "left", tab: undefined });
        next.participants[0].legs.push({ callLegId: "L8", status: "answered", type: "web", live: true, tab: "c0de" });
        call.remember(next);
        assert.equal(call.volumeOf("L8"), 0, "a new tab");
        Object.assign(next.participants[0].legs[2], { status: "left", movedFromLegId: "L7" });
        next.participants[0].legs.push({ callLegId: "L9", status: "answered", type: "web", live: true, tab: "beef", movedFromLegId: "L8" });
        assert.equal(call.volumeOf("L9"), 1, "the same one, moved twice");
        call.setVolume("L9", 0);
        // what is said in a tab is captioned with it
        call.remember(tabs("T1"));
        call.onCaption({ rtc: "caption", leg: "L2", seq: 1, name: "Bob", text: "Hello" });
        call.onCaption({ rtc: "caption", leg: "L7", seq: 1, name: "Ann", text: "Me" });
        assert.deepEqual(state.captions.lines.slice(-2).map((line) => line.name), ["Bob · c1d2", "Your tab 9b7e"]);
        // the people: a row for each tab, with its own hand
        state.remotes.L3.hand = true;
        const list = Object.assign({ call: state }, dock.methods), rows = list.peopleRows(state.calls.T1);
        assert.deepEqual(rows.map((row) => [row.name, row.first, list.handOf(row)]), [["Ann · this tab", true, false], ["Your tab 9b7e", false, false],
            ["Bob · c1d2", true, false], ["Bob · d4e5", false, true]]);
        // a guest's page has no user: nobody is its own
        call.me = undefined;
        const guest = tabs("T1");
        guest.participants.forEach((p) => delete p.userId);
        state.calls.T1 = guest;
        assert.equal(call.isOwnLeg("L7"), false);
    } finally {
        call.me = "ann";
        state.captions.lines = [];
        state.volumes = {};
        reset();
    }
});

test("a call of two is of two people with a page each: not one with two tabs, of the user's or of the other", () => {
    reset();
    Object.assign(state, { current: "T2", legId: "L1", phase: "connected", calls: { T2: view("T2") } });
    call.remote("L2");
    assert.equal(call.oneToOne(), true);
    const alone = tabs("T2");
    alone.participants.pop();
    state.calls.T2 = alone;
    state.remotes = {};
    call.remote("L7");
    assert.equal(call.oneToOne(), false, "the user with their own other tab");
    state.calls.T2 = tabs("T2");
    state.remotes = {};
    for (const id of ["L2", "L3"]) call.remote(id);
    assert.equal(call.oneToOne(), false);
    reset();
});

test("a tab beside another: it asks with its own id in the body, joins to listen, moves from the tab it names, and its own leg is no other's", async () => {
    reset();
    const prior = { request: moqui.request, connect: call.connect, prepareKeys: call.prepareKeys, tab: moqui.tab };
    const asked = [];
    moqui.tab = { id: "0f1e2d3c4b5a", label: "0f1e" };
    moqui.request = async (url, options) => {
        asked.push([url.split("/").pop(), Object.assign({}, options.params)]);
        assert.ok(!url.includes(moqui.tab.id));
        if (options.method === "GET") assert.ok(!JSON.stringify(options.params).includes(moqui.tab.id), "an address is logged");
        return { json: { callLegId: "N1", call: tabs("T3") } };
    };
    Object.assign(call, { connect: () => call.fetchIceServers(state.current), prepareKeys: () => Promise.resolve(null) });
    const opened = navigator.mediaDevices.getUserMedia;
    let devices = 0;
    navigator.mediaDevices.getUserMedia = async () => { devices += 1; return stream("audio", "video"); };
    try {
        assert.deepEqual(call.legsElsewhere(tabs("T3")).map((leg) => leg.callLegId), ["L1", "L7"]);
        await call.joinHereToo("T3", { through: "/apps/hall/R1" });
        assert.deepEqual(asked[0], ["joinCall", { callSessionId: "T3", tab: moqui.tab.id }]);
        assert.deepEqual(asked.find(([name]) => name === "iceServers")[1], { callSessionId: "T3", callLegId: "N1" });
        assert.deepEqual([state.current, state.legId, state.listenOnly, state.muted, devices], ["T3", "N1", true, true, 0]);
        call.hangUp("left");
        asked.length = 0;
        await call.moveHere("T3", { fromLegId: "L7", listenOnly: true, through: "/apps/hall/R1" });
        assert.deepEqual(asked[0], ["moveCall", { callSessionId: "T3", tab: moqui.tab.id, fromLegId: "L7" }]);
        call.hangUp("left");
        // loaded again: the view has this tab's leg, which is joined again and not moved, and is the one that leaves
        moqui.tab = { id: "9b7e2d3c4b5a", label: "9b7e" };
        assert.equal(call.legElsewhere(tabs("T3")), false);
        asked.length = 0;
        await call.leaveElsewhere(tabs("T3"));
        assert.deepEqual(asked.map(([name, params]) => [name, params.callLegId]), [["leaveCall", "L7"]]);
        // a page of neither tab leaves the call with both
        moqui.tab = { id: "ffff2d3c4b5a", label: "ffff" };
        asked.length = 0;
        await call.leaveElsewhere(tabs("T3"));
        assert.deepEqual(asked.map(([name, params]) => [name, params.callLegId]), [["leaveCall", "L1"], ["leaveCall", "L7"]]);
        // another tab's leg on hold is not this page's to resume; its own is
        const held = tabs("T3");
        Object.assign(held.participants[0].legs[1], { held: true, live: false });
        call.remember(held);
        assert.equal(state.held, null);
        moqui.tab = { id: "9b7e2d3c4b5a", label: "9b7e" };
        call.remember(held);
        assert.equal(state.held && state.held.legId, "L7");
    } finally {
        call.hangUp("ended");
        moqui.request = prior.request;
        moqui.tab = prior.tab;
        navigator.mediaDevices.getUserMedia = opened;
        sessionStorage.removeItem(moqui.scopedKey("moqui.call.paths"));
        Object.assign(call, { connect: prior.connect, prepareKeys: prior.prepareKeys, paths: {} });
        reset();
    }
});

test("a join or a start given up leaves the leg it is given, and neither enters the call nor takes the place of the one this page is in", async () => {
    reset();
    const prior = { request: moqui.request, connect: call.connect, prepareKeys: call.prepareKeys, send: call.send };
    const asked = [];
    let answer = null, connected = null;
    moqui.request = (url, options) => {
        asked.push([url.split("/").pop(), options.params.callSessionId, options.params.callLegId]);
        if (!/(join|start|move)Call$/.test(url)) return Promise.resolve({ json: {} });
        return new Promise((resolve) => { answer = () => resolve({ json: { callSessionId: "G2", callLegId: "N2" } }); });
    };
    Object.assign(call, { connect: () => new Promise((resolve) => { connected = resolve; }), prepareKeys: () => Promise.resolve(null), send: () => {} });
    const left = () => asked.filter(([name]) => name === "leaveCall");
    const own = stream("audio");
    let stopped = 0;
    own.getTracks()[0].stop = () => { stopped += 1; };
    try {
        for (const ask of [(options) => call.joinCall("G2", options), (options) => call.startCall({ chatRoomId: "R2", quiet: true }, options), (options) => call.moveHere("G2", options)]) {
            asked.length = 0;
            Object.assign(state, { current: "G1", legId: "L1", phase: "connected", calls: { G1: view("G1") } });
            const giving = new AbortController(), joining = ask({ listenOnly: true, stream: own, signal: giving.signal, through: "/apps/hall/R2" });
            giving.abort();
            answer();
            assert.deepEqual(await joining, { reasonCode: "aborted" });
            assert.deepEqual([state.current, state.legId, left()], ["G1", "L1", [["leaveCall", "G2", "N2"]]]);
            asked.length = 0;
            assert.equal((await ask({ listenOnly: true, signal: giving.signal })).reasonCode, "aborted");
            assert.deepEqual(asked, [], "given up before it was asked: nothing is");
        }
        assert.equal(stopped, 3, "the lobby's devices go off");
        // the call this page has on hold is asked for, and given up: the leg is the held one, which stays
        reset();
        asked.length = 0;
        state.held = { callSessionId: "G2", legId: "N2" };
        const back = new AbortController(), asking = call.joinCall("G2", { listenOnly: true, signal: back.signal, through: "/apps/hall/R2" });
        back.abort();
        answer();
        assert.equal((await asking).reasonCode, "aborted");
        assert.deepEqual([left(), state.held.legId], [[], "N2"]);
        // given up as its media is on its way: out again; once it is in, a late abort is nothing
        reset();
        asked.length = 0;
        const giving = new AbortController(), joining = call.joinCall("G2", { listenOnly: true, signal: giving.signal, through: "/apps/hall/R2" });
        answer();
        while (!connected) await new Promise((resolve) => setTimeout(resolve, 5));
        assert.equal(state.current, "G2");
        giving.abort();
        assert.deepEqual([state.current, left()], [null, [["leaveCall", "G2", "N2"]]]);
        connected();
        assert.equal((await joining).reasonCode, "aborted");
        connected = null;
        const late = new AbortController(), entered = call.joinCall("G2", { listenOnly: true, signal: late.signal, through: "/apps/hall/R2" });
        answer();
        while (!connected) await new Promise((resolve) => setTimeout(resolve, 5));
        connected();
        await entered;
        late.abort();
        assert.equal(state.current, "G2");
    } finally {
        call.hangUp("ended");
        moqui.request = prior.request;
        sessionStorage.removeItem(moqui.scopedKey("moqui.call.paths"));
        Object.assign(call, { connect: prior.connect, prepareKeys: prior.prepareKeys, send: prior.send, paths: {} });
        reset();
    }
});

test("the bar of a call the user is in elsewhere is not shown over that call's own lobby, which has its buttons, Leave too", () => {
    reset();
    const dock = moqui.qvtComponents["m-call-dock"], lobby = moqui.qvtComponents["m-call"];
    const page = (path, id) => {
        const vm = { call: state, $root: { currentPathList: ["qapps", "BasicComms"].concat(path), currentParameters: { callSessionId: id } } };
        for (const name of ["panelShown", "lobbies", "elsewhere"]) vm[name] = dock.computed[name].call(vm);
        return vm.elsewhere.map((one) => one.callSessionId);
    };
    const canLeave = (id) => lobby.computed.canLeave.call({ known: state.calls[id] });
    try {
        state.calls = { T1: tabs("T1"), T2: tabs("T2"), T3: tabs("T3", { myLegStatus: null }) };
        assert.deepEqual(page(["Chat"]), ["T1", "T2"]);
        assert.deepEqual(page(["Calls", "Call"], "T1"), ["T2"], "its screen");
        state.panel = "T2";
        assert.deepEqual(page(["Chat"]), ["T1"], "its panel");
        assert.deepEqual(["T1", "T2", "T3"].map(canLeave), [true, true, false]);
        state.held = { callSessionId: "T1", legId: "L7" };
        state.current = "T2";
        assert.deepEqual([page(["Chat"]), canLeave("T1"), canLeave("T2")], [[], false, false], "on hold here, and in it");
        // a page that asks in its own way, twice over for a moment
        Object.assign(state, { held: null, current: null, panel: null });
        const ends = [call.showLobby("T1"), call.showLobby("T1"), call.showLobby(null)];
        const seen = ends.map((end) => { const now = page(["hall"]); end(); end(); return now; });
        assert.deepEqual([...seen, page(["hall"])], [["T2"], ["T2"], ["T1", "T2"], ["T1", "T2"]]);
        for (const word of ["m-call-move", "m-call-here-too", "m-call-leave-elsewhere"]) assert.ok(lobby.template ? lobby.template.includes(word) : String(lobby.render).includes(word), word);
    } finally {
        reset();
    }
});

test("a call through a screen that says what it has not is offered none of that in the call's windows, also after a reload; and all else", async () => {
    reset();
    if (!window.Vue) await new Promise((resolve, fail) => document.head.append(Object.assign(document.createElement("script"), { src: "/libs/vue/vue.global.prod.js", onload: resolve, onerror: fail })));
    const prior = { request: call.request, connect: call.connect, prepareKeys: call.prepareKeys, captions: state.captions, recordingOf: state.recordingOf, me: call.me };
    const leg = (callLegId, type) => ({ callLegId, type, status: "answered", live: true });
    const known = view("W1", { kind: "group", status: "active", participants: [
        { callParticipantId: "P1", userId: "ann", displayName: "Ann", role: "host", identity: "local", admission: "admitted", inCall: true, legs: [leg("L1", "web")] },
        { callParticipantId: "P2", userId: "bob", displayName: "Bob", role: "member", identity: "local", admission: "admitted", inCall: true, legs: [leg("L2", "web")] },
        { callParticipantId: "P3", displayName: "Guest", admission: "waiting", legs: [] },
        { callParticipantId: "P4", displayName: "Phone", identity: "phone", inCall: true, legs: [leg("L4", "pstn")] }] });
    // which controls need which transition, by the words a person finds them by
    const NEEDS = { addParticipant: ["Add people", "Add a participant"], transferCall: ["Transfer"], mergeCalls: ["Merge another call"], toMeeting: ["Make it a meeting"],
        holdCall: ["Hold"], startPresenter: ["Add Assist presenter"], sendDtmf: ["Keypad"], startCallAssist: ["Stop Assist listening"], setAssistLook: ["Let Assist look at shared screens"],
        setAssistDirector: ["May ask Assist"], startCallTranscript: ["Transcript"], saveTranscript: ["Save the transcript"], startCaptions: ["Turn off captions"], startRecording: ["Record"],
        endCall: ["End for everyone"], removeParticipant: ["Remove from the call"], admitGuest: ["Let in"] };
    const words = [...new Set(Object.values(NEEDS).flat())];
    /** The words on the controls of the call's windows, each made of its own template, with what it is made of as plain boxes. */
    const offered = () => ["m-call", "m-call-compact"].flatMap((name) => {
        const made = ["m-call", "m-call-compact", "m-call-actions"], root = document.createElement("div");
        const app = Vue.createApp({ ...moqui.qvtComponents[name], render: undefined }, name === "m-call" ? { callSessionId: "W1" } : { view: known, label: {} });
        for (const tag of new Set(made.flatMap((one) => [...moqui.qvtComponents[one].template.matchAll(/<((?:q|m)-[a-z-]+)/g)].map(([, tag]) => tag))))
            app.component(tag, tag === "m-call-actions" ? { ...moqui.qvtComponents[tag], render: undefined }
                : { props: ["label"], render() { return Vue.h("div", [this.label, ...Object.values(this.$slots).map((slot) => slot({}))]); } });
        app.config.globalProperties.$q = { screen: { width: 1400 } };
        app.config.warnHandler = () => {};
        app.mount(root);
        const found = [...root.querySelectorAll("*")].flatMap((one) => [one.getAttribute("aria-label"), one.children.length ? null : one.textContent, [...one.childNodes].filter((n) => n.nodeType === 3).map((n) => n.data).join("").trim()]);
        app.unmount();
        return found.filter(Boolean);
    });
    const missing = () => { const found = new Set(offered()); return words.filter((word) => !found.has(word)); };
    call.request = () => Promise.resolve({ call: known });
    Object.assign(call, { me: "ann", connect: () => Promise.resolve(null), prepareKeys: () => Promise.resolve(null) });
    try {
        state.calls = { W1: known, W2: view("W2") };
        state.movedAway = { callSessionId: "W1" };
        await call.join("W1", "L1", { through: "/apps/hall/R1", listenOnly: true });
        assert.equal(state.movedAway, null, "in it again, so it is not elsewhere any more");
        Object.assign(state, { participantsOpen: true, captions: { allowed: true, on: true, lines: [], assistAllowed: true, assist: true, assistLook: false, transcriptAllowed: true },
            recordingOf: { W1: { enabled: true, canRecord: true, recording: null } } });
        assert.deepEqual(missing(), [], "a screen that says nothing has all");
        const names = Object.keys(NEEDS);
        for (const [name, own] of Object.entries(NEEDS)) {
            call.keepPath("W1", "/apps/hall/R1", [name]);
            // what is in the menu of another goes with it
            const inside = { startCallTranscript: ["Save the transcript"] }[name] || [];
            assert.deepEqual(missing().sort(), [...own, ...inside].sort(), name);
        }
        call.keepPath("W1", "/apps/hall/R1", names);
        assert.deepEqual(missing(), words);
        assert.ok(!offered().includes("More call actions"), "an empty menu is none");
        assert.ok(["Leave", "Mute"].every((word) => offered().includes(word)), "what is of the media alone stays");
        // off hold it is joined by its path alone, which says no more than was known; another page of the tab knows it too
        call.keepPath("W1", "/apps/hall/R1");
        assert.deepEqual([call.has("addParticipant"), call.has("joinCall"), call.has("addParticipant", "W2")], [false, true, true]);
        state.without = {};
        call.paths = call.keptPaths();
        assert.deepEqual([call.paths.W1, state.without.W1], ["/apps/hall/R1", names]);
        call.keepPath("W1", null);
        assert.equal(call.has("addParticipant"), true);
    } finally {
        call.hangUp("ended");
        sessionStorage.removeItem(moqui.scopedKey("moqui.call.paths"));
        Object.assign(call, { request: prior.request, connect: prior.connect, prepareKeys: prior.prepareKeys, me: prior.me, paths: {} });
        Object.assign(state, { captions: prior.captions, recordingOf: prior.recordingOf, without: {}, participantsOpen: false });
        reset();
    }
});

test("a call is called by its chat room's name wherever it is named, else by the other people, and never by the user's own", () => {
    reset();
    const dock = moqui.qvtComponents["m-call-dock"], compact = moqui.qvtComponents["m-call-compact"], ME = { userId: "ann", displayName: "Ann" };
    const people = [ME, { userId: "bob", displayName: "Bob" }, { userId: "cy", displayName: "Cy" }];
    const ringer = (one) => dock.methods.fromName.call({ call: state }, one);
    try {
        assert.equal(call.titleOf({ roomName: "Weekly review", participants: people }), "Weekly review");
        assert.equal(call.titleOf({ participants: people }), "Bob, Cy");
        assert.equal(call.titleOf({ participants: [ME], startedByUserId: "bob", startedByName: "Bob" }), "Bob");
        assert.deepEqual([{ participants: [ME], startedByUserId: "ann", startedByName: "Ann" }, null].map(call.titleOf), ["Call", "Call"]);
        assert.equal(call.nameOfCall(null), "");
        assert.equal(compact.computed.title.call({ view: { roomName: "Weekly review", participants: people } }), "Weekly review");
        call.remember(view("N1", { roomName: "Weekly review", myLegId: "L1", participants: [{ userId: "ann", displayName: "Ann", legs: [{ callLegId: "L1", status: "answered", held: true, live: false }] }] }));
        assert.equal(state.held && state.held.name, "Weekly review");
        // who rings is who the ring says, not the host, and never the user
        const room = { callSessionId: "N2", roomName: "Weekly review", startedByUserId: "ann", startedByName: "Ann", participants: [Object.assign({ role: "host" }, ME), people[1]] };
        assert.equal(ringer(room), "Someone");
        call.receive({ message: JSON.stringify({ kind: "call", action: "ring", callSessionId: "N2", from: { userId: "cy", name: "Cy" } }) });
        assert.equal(ringer(room), "Cy");
        call.remember(Object.assign({ status: "ended" }, room));
        assert.equal(state.callers.N2, undefined);
    } finally {
        reset();
    }
});

test("the lobby of a call that this page left turns no camera or microphone on by itself, nor the camera for who asked for a voice call", async () => {
    reset();
    const lobby = moqui.qvtComponents["m-call"], prior = { request: call.request, media: call.getMedia, send: call.send };
    const asked = [], settle = () => new Promise((resolve) => setTimeout(resolve, 10));
    let started = null;
    call.request = async (name) => (name === "callState" ? { call: view("W1", { myLegStatus: null }) } : name === "startCall" ? started : {});
    call.getMedia = async (video) => { asked.push(video ? "both" : "audio"); return stream(...(video ? ["audio", "video"] : ["audio"])); };
    call.send = () => {};
    const open = async () => {
        const page = Object.assign({ callSessionId: "W1", $root: {}, inThis: false, keysInShell: false, listenOnly: false }, lobby.methods, { startMeter() {}, listDevices() {} });
        Object.assign(page, lobby.data.call(page));
        page.load();
        await settle();
        return page;
    };
    call.vm = { currentPathList: [], currentParameters: {}, setUrl() {} };
    try {
        assert.deepEqual([(await open()).video, asked.splice(0)], [true, ["both"]]);
        for (const reason of ["left", "moved"]) {
            Object.assign(state, { current: "W1", legId: "L1" });
            call.hangUp(reason);
            const page = await open();
            assert.deepEqual([page.video, !!page.preview, asked.splice(0)], [false, true, []], reason);
            // the window that showed the call itself is that lobby from then on
            page.stopPreview();
            page.video = true;
            lobby.watch.inThis.call(page, false);
            await settle();
            assert.deepEqual([page.video, asked.splice(0)], [false, []]);
            // the camera turned on by the person is on
            page.video = true;
            page.pick({});
            await settle();
            assert.deepEqual(asked.splice(0), ["both"]);
        }
        // a call that goes on already is asked about as it was asked for
        for (const video of [false, true]) {
            started = { reasonCode: "callActive", callSessionId: "W1" };
            await call.startCall({ chatRoomId: "R1", video });
            assert.equal((await open()).video, video);
        }
    } finally {
        Object.assign(call, { request: prior.request, getMedia: prior.media, send: prior.send, asked: {} });
        call.left.clear();
        reset();
    }
});

test("where no window floats a call is a line of its buttons at the page's foot, above what the page has there; the bar of a call elsewhere becomes a button once it was read, and is gone where it is put away", () => {
    reset();
    const dock = moqui.qvtComponents["m-call-dock"], prior = { float: moqui.floats.canFloat, clock: Date.now };
    let now = 1000000;
    Date.now = () => now;
    moqui.floats.canFloat = () => false;
    const root = { currentPathList: ["qapps", "BasicComms", "Chat"], currentParameters: {} };
    const app = Vue.createApp({ data: () => ({ page: root }), methods: { t: (text) => text }, render: () => null, ...{ mixins: [{ data: dock.data, computed: dock.computed, methods: dock.methods,
        watch: { elsewhere: dock.watch.elsewhere } }] } });
    const place = document.body.appendChild(document.createElement("div")), foot = document.body.appendChild(document.createElement("div"));
    foot.dataset.pageFoot = "";
    foot.style.cssText = "position:fixed;left:0;right:0;bottom:0;height:90px";
    const vm = app.mount(place), seen = () => [vm.elsewhereWhole, vm.elsewhereFolded].map((list) => list.map((one) => one.callSessionId).join());
    try {
        Object.assign(state, { current: "C1", legId: "L1", calls: { C1: view("C1"), T1: view("T1"), T2: view("T2") } });
        vm.$root.currentPathList = root.currentPathList;
        assert.deepEqual([vm.small, vm.folded, vm.windowAway], [true, true, true], "folded from the start: it shows nobody");
        state.smallFolded = false;
        assert.deepEqual([vm.folded, vm.windowAway], [false, false]);
        vm.measureFoot();
        assert.equal(vm.foot, 90);
        foot.remove();
        vm.measureFoot();
        assert.equal(vm.foot, 0);
        dock.watch.elsewhere.handler.call(vm, vm.elsewhere);
        assert.deepEqual(seen(), ["T1,T2", ""]);
        now += 9000;
        vm.tick();
        assert.deepEqual(seen(), ["T1,T2", ""]);
        now += 2000;
        vm.tick();
        assert.deepEqual(seen(), ["", "T1,T2"]);
        vm.unfold(vm.elsewhereFolded[0]);
        assert.deepEqual(seen(), ["T1", "T2"]);
        vm.putAway.T1 = true;
        assert.deepEqual(seen(), ["", "T2"]);
        // away for as long as the dock or the page that covers it says so
        call.windowAway = undefined;
        call.awayBy.clear();
        const away = [["venue", true], ["dock", true], ["venue", false], ["dock", false]].map(([by, on]) => { call.setWindowAway(on, by); return call.windowAway; });
        assert.deepEqual(away, [true, true, true, false]);
    } finally {
        Date.now = prior.clock;
        moqui.floats.canFloat = prior.float;
        app.unmount();
        place.remove();
        foot.remove();
        state.smallFolded = true;
        reset();
    }
});

test("what an app adds to a call is offered where its script says it leads somewhere, and by its condition alone where none speaks for it", () => {
    const { ext } = moqui, one = { name: "hall.enter", condition: { field: "chatRoomId", op: "truthy" } }, item = { callSessionId: "C1", chatRoomId: "R1" };
    const rooms = Vue.reactive({}), offered = Vue.computed(() => ext.matches(one, item));
    assert.deepEqual([ext.matches(one, item), ext.matches(one, {})], [true, false]);
    ext.offer("hall.enter", ({ chatRoomId }) => !!rooms[chatRoomId]);
    assert.equal(offered.value, false);
    rooms.R1 = true;
    assert.deepEqual([offered.value, ext.matches(one, {})], [true, false]);
});

test("a call window that closed before the call's state came turns no camera or microphone on", async () => {
    reset();
    const lobby = moqui.qvtComponents["m-call"], prior = { request: call.request, media: call.getMedia };
    let answer = null, devices = 0;
    call.request = () => new Promise((resolve) => { answer = () => resolve({ call: view("W1", { myLegStatus: null }) }); });
    call.getMedia = async () => { devices += 1; return stream("audio"); };
    const windowOf = () => Object.assign({ callSessionId: "W1", call: state, view: null, loading: false, preview: null, previewAsking: null, video: false,
        inThis: false, keysInShell: false, listenOnly: false, startMeter() {}, listDevices() {} }, lobby.methods, { startMeter() {}, listDevices() {} });
    try {
        for (const [closes, wanted] of [[false, 1], [true, 1]]) {
            const page = windowOf();
            page.load();
            if (closes) lobby.beforeUnmount.call(page);
            answer();
            await new Promise((resolve) => setTimeout(resolve, 20));
            assert.equal(devices, wanted, closes ? "closed: nothing more is turned on" : "open: its preview");
        }
    } finally {
        call.request = prior.request;
        call.getMedia = prior.media;
        reset();
    }
});

test("two tabs of one browser in an encrypted call give each other their keys in the browser, by the roster's rules", async () => {
    const keys = moqui.callKeys, prior = moqui.crypto, told = [], sent = [];
    let hear = null;
    moqui.crypto = { onToDevice: (fn) => { hear = fn; return () => {}; }, devicesOf: async () => [], tellTabs: async (type, content) => { told.push(Object.assign({ type }, content)); },
        sendToDevices: async (targets) => { sent.push(targets); return { sent: 1, devices: targets }; } };
    const leg = (callLegId, deviceId, keyIndex) => ({ callLegId, status: "answered", type: "web", deviceId, keyIndex, keyGeneration: 1 });
    const roster = (...own) => ({ callSessionId: "EK", status: "active", participants: [{ userId: "ann", legs: [leg("ME", "DA", 1)].concat(own) },
        { userId: "bob", legs: [leg("BOB", "DB", 2)] }] });
    const event = (more, content) => Object.assign({ type: "io.moqui.call.key", senderUserId: "ann", senderDeviceId: "DA",
        content: Object.assign({ callSessionId: "EK", callLegId: "ME2", kid: 3 * 65536 + 1, suite: 4, key: "AAAAAAAAAAAAAAAAAAAAAA==" }, content) }, more);
    try {
        keys.begin("EK", "ME");
        keys.onView(roster(leg("PHONE", "DP", 4)));
        await keys.rotate();
        assert.deepEqual(told, [], "no other tab of this browser is in the call");
        keys.onView(roster(leg("ME2", "DA", 3)));
        await keys.rotate();
        assert.equal(told.length, 1);
        assert.deepEqual([told[0].callSessionId, told[0].callLegId, Math.floor(told[0].kid / 65536)], ["EK", "ME", 1]);
        assert.ok(sent.every((targets) => targets.every((one) => one.userId !== "ann" || !one.deviceIds.includes("DA"))), "nothing of it to the server");
        for (const [why, wrong] of [["another user", event({ senderUserId: "eve" })], ["another device", event({ senderDeviceId: "DP" })],
            ["another leg's key index", event({}, { kid: 2 * 65536 + 1 })], ["another call", event({}, { callSessionId: "EX" })], ["this page's own leg", event({}, { callLegId: "ME", kid: 65537 })]]) {
            hear(wrong);
            assert.equal(keys.legState("ME2"), "waiting", why);
            assert.equal(keys.legState("ME"), "waiting", why);
        }
        hear(event());
        assert.equal(keys.legState("ME2"), "keys");
    } finally {
        keys.end();
        moqui.crypto = prior;
    }
});

test("a declined call's quick text goes to the caller's direct room, sealed in an encrypted room", async () => {
    reset();
    const posted = [];
    const sealed = [];
    const request = moqui.request;
    const chat = moqui.chat;
    const crypto = moqui.crypto;
    let encrypted = false;
    moqui.request = (url, options) => {
        posted.push([url.replace(/^.*\/(\w+)$/, "$1"), (options && options.params) || {}]);
        if (url.endsWith("/declineCall")) return Promise.resolve({ json: { call: null } });
        if (url.endsWith("/createDirect")) return Promise.resolve({ json: { chatRoomId: "D7" } });
        if (url.endsWith("/room")) return Promise.resolve({ json: { room: { encrypted }, memberList: [{ userId: "ann" }, { userId: "bob" }] } });
        return Promise.resolve({ json: { eventSeq: 1 } });
    };
    moqui.chat = { escapeHtml: (text) => String(text), sealMessage: (roomId, members, html) => { sealed.push([roomId, members, html]); return Promise.resolve({ encryptedJson: "{}", mentionUserIds: "" }); } };
    moqui.crypto = {};
    try {
        state.calls.C1 = view("C1", { myLegStatus: "offered", startedByUserId: "bob", chatRoomId: "R1" });
        const direct = await call.declineWithText("C1", "Can't talk now");
        assert.equal(direct.texted, true);
        assert.deepEqual(posted.map((p) => p[0]), ["declineCall", "room", "send"]);
        assert.equal(posted[2][1].chatRoomId, "R1");
        assert.equal(posted[2][1].body, "Can't talk now");
        // a group call: the caller's direct room with the user, found or made; an encrypted one gets ciphertext only
        posted.length = 0;
        encrypted = true;
        state.calls.G1 = view("G1", { kind: "group", myLegStatus: "offered", startedByUserId: "bob", chatRoomId: "R2" });
        const group = await call.declineWithText("G1", "Later");
        assert.equal(group.texted, true);
        assert.deepEqual(posted.map((p) => p[0]), ["declineCall", "createDirect", "room", "send"]);
        assert.equal(posted[1][1].userIds, "bob");
        assert.equal(posted[1][1].encrypted, undefined, "the default where the page can encrypt");
        assert.deepEqual(sealed, [["D7", ["ann", "bob"], "Later"]]);
        assert.equal(posted[3][1].body, undefined, "no plain text to an encrypted room");
        assert.equal(posted[3][1].encryptedJson, "{}");
        // a phone call's caller has no chat room: declined, nothing sent
        posted.length = 0;
        state.calls.P1 = view("P1", { kind: "phone", myLegStatus: "offered", startedByUserId: null, chatRoomId: null });
        const phone = await call.declineWithText("P1", "Later");
        assert.equal(phone.texted, false);
        assert.deepEqual(posted.map((p) => p[0]), ["declineCall"]);
        // a page that can encrypt takes the default; one that cannot (a desktop app window) asks for the plain direct room,
        // so no encrypted room is made that it cannot write in (Comms-Messaging §6.5)
        assert.equal(posted.length, 1);
        posted.length = 0;
        moqui.crypto = { elsewhere: () => true };
        encrypted = false;
        state.calls.C3 = view("C3", { kind: "group", myLegStatus: "offered", startedByUserId: "bob", chatRoomId: "R3" });
        await call.declineWithText("C3", "Not now");
        assert.equal(posted[1][0], "createDirect");
        assert.equal(posted[1][1].encrypted, "false");
    } finally {
        moqui.request = request;
        moqui.chat = chat;
        moqui.crypto = crypto;
    }
});

test("call waiting: a refused hold keeps the call and answers nothing; a held leg that moved or a reloaded page's held leg", async () => {
    reset();
    const request = moqui.request;
    const answer = call.answer;
    const answered = [];
    let refuse = true;
    moqui.request = (url) => {
        if (url.endsWith("/holdOwnLeg")) return Promise.resolve({ json: refuse ? { reasonCode: "notFound", errors: "Call not found" } : { callLegId: "L1" } });
        return Promise.resolve({ json: {} });
    };
    call.answer = (id) => { answered.push(id); return Promise.resolve({}); };
    try {
        Object.assign(state, { current: "C1", legId: "L1", phase: "connected" });
        const out = await call.holdAndAnswer("C2", false);
        assert.equal(out.reasonCode, "notHeld");
        assert.equal(state.current, "C1", "the call goes on");
        assert.deepEqual(answered, []);
        refuse = false;
        await call.holdAndAnswer("C2", false);
        assert.deepEqual(state.held && [state.held.callSessionId, state.held.legId], ["C1", "L1"]);
        assert.deepEqual(answered, ["C2"]);
        // the held leg taken to another device: held here no more
        call.movedElsewhere("C1", ["L1"]);
        assert.equal(state.held, null);
        assert.deepEqual(state.movedAway, { callSessionId: "C1" });
        // a reloaded page: the view marks the user's leg held, with no socket holding it
        reset();
        const reloaded = view("C3");
        reloaded.participants[0].legs[0].held = true;
        reloaded.participants[0].legs[0].live = false;
        call.remember(reloaded);
        assert.deepEqual(state.held && [state.held.callSessionId, state.held.legId, state.held.name], ["C3", "L1", "Bob"]);
        call.remember(view("C3", { status: "ended" }));
        assert.equal(state.held, null, "a held call that ended");
    } finally {
        moqui.request = request;
        call.answer = answer;
    }
});

test("a ring that expired rings no more, and one ringing stops when its time runs out while the call goes on", async () => {
    reset();
    const ring = call.ring;
    call.ring = () => {};
    try {
        call.remember(view("R1", { status: "ringing", myLegStatus: "offered", ringExpireDate: Date.now() - 1000 }));
        assert.deepEqual(state.ringing, [], "expired before it was seen");
        call.remember(view("R2", { status: "active", myLegStatus: "offered", ringExpireDate: Date.now() + 100 }));
        assert.deepEqual(state.ringing, ["R2"]);
        for (let i = 0; i < 200 && state.ringing.length; i++) await new Promise((resolve) => setTimeout(resolve, 10));
        assert.deepEqual(state.ringing, [], "its ring's time ran out");
        // a ring with no expiry rings until the call says otherwise
        call.remember(view("R3", { status: "ringing", myLegStatus: "offered" }));
        assert.deepEqual(state.ringing, ["R3"]);
        call.remember(view("R3", { status: "ended", myLegStatus: "canceled" }));
        assert.deepEqual(state.ringing, []);
    } finally {
        call.ring = ring;
    }
});

// MD6 check 7 on the emulator: the m-call screen's own load and watcher, with what its template and computed values give
test("the phone's Answer: the call's screen answers the call the app hands it, the next one answered while the same screen shows, and a late answer of the call before takes nothing", async () => {
    reset();
    const host = window.moquiDesktop;
    const saved = { request: call.request, answer: call.answer, loadRecording: call.loadRecording };
    const answered = [];
    const told = [];
    const taken = new Set();
    // the app's one answer for each call it rang (`call_take_answer`)
    const heldTakes = {};
    window.moquiDesktop = { takeAnswer: (id) => heldTakes[id] ? new Promise((resolve) => { heldTakes[id] = () => resolve(!taken.has(id) && taken.add(id) && true); })
        : Promise.resolve(!taken.has(id) && taken.add(id) && true),
        callState: (id, what) => { told.push(id + ":" + what); return Promise.resolve(); } };
    // callState answers at once, but for a call whose answer is held until let go
    const held = {};
    const views = { B1: view("B1", { status: "ended", myLegStatus: "left" }) };
    call.request = (name, params) => {
        const id = params.callSessionId;
        const answer = () => ({ call: views[id] || view(id, { status: "ringing", myLegStatus: "offered" }) });
        if (name === "callState" && held[id]) return new Promise((resolve) => { held[id] = () => resolve(answer()); });
        return Promise.resolve(name === "callState" ? answer() : {});
    };
    const videos = {};
    call.answer = (id, video) => { answered.push(id); videos[id] = video; return Promise.resolve({ callLegId: "L-" + id }); };
    call.loadRecording = () => {};
    const screen = moqui.qvtComponents["m-call"];
    const vm = Object.assign(screen.data.call({ $root: { currentParameters: {} } }), { callSessionId: "A1", $root: { currentParameters: { answer: "true" } },
        e2eeUnsupported: false, offline: false, keysInShell: false, inThis: false, startPreview() {} });
    Object.keys(screen.methods).filter((name) => !["startPreview"].includes(name)).forEach((name) => { vm[name] = screen.methods[name].bind(vm); });
    const settle = () => new Promise((resolve) => setTimeout(resolve, 20));
    const open = (id) => { vm.callSessionId = id; screen.watch.callSessionId.call(vm); };
    try {
        vm.$root.currentParameters.video = "false";
        vm.load();
        await settle();
        assert.deepEqual(answered, ["A1"], "the call answered on the phone is answered here");
        // left, its screen still showing: the phone answers the next call, which opens on the same screen
        delete vm.$root.currentParameters.video;
        open("A2");
        await settle();
        assert.deepEqual(answered, ["A1", "A2"], "the next call answered on the phone is answered too");
        assert.deepEqual(videos, { A1: false, A2: true }, "with sound alone when the camera was refused, and the next with video");
        vm.load();
        await settle();
        assert.deepEqual(answered, ["A1", "A2"], "a load again answers nothing twice");
        // a call left (its screen's load after the leave, its answer slow), and the next call answered on the phone opens
        // the screen before that answer comes: the late answer of the call left takes nothing of the next one
        open("B1");
        await settle();
        held.B1 = true;
        held.B2 = true;
        vm.load();
        open("B2");
        held.B1();
        await settle();
        held.B2();
        await settle();
        assert.deepEqual(answered, ["A1", "A2", "B2"], "the next call is answered, not told left by the late answer");
        assert.ok(!told.includes("B2:left"), "the app is not told the next call was left: " + told.join(", "));
        // the app's answer for a call comes after the screen moved on to the next call: that call is not answered from
        // the next one's view, and the app is told it was left
        heldTakes.C1 = true;
        open("C1");
        await settle();
        open("C2");
        await settle();
        heldTakes.C1();
        await settle();
        assert.deepEqual(answered, ["A1", "A2", "B2", "C2"], "C1 not answered from C2's view");
        assert.ok(told.includes("C1:left"), "the app is told C1 was left: " + told.join(", "));
    } finally {
        window.moquiDesktop = host;
        Object.assign(call, saved);
    }
});

// plans/archive/Comms-Messaging.md §8.3 items 4, 5 and 7, the mobile app's side: the speaker button chooses the native call's
// route, the app's picture-in-picture shows the video only, and Telecom's hold and resume reach the call
test("the mobile app's native call: its audio routes, picture-in-picture, Telecom's hold, and the held call left", async () => {
    reset();
    const host = window.moquiDesktop;
    const told = [];
    const routes = [];
    window.moquiDesktop = {
        callState: (id, what) => { told.push(id + ":" + what); return Promise.resolve(); },
        callAudioRoute: (route) => { routes.push(route); return Promise.resolve(true); }
    };
    const request = moqui.request;
    moqui.request = (url) => Promise.resolve({ json: url.endsWith("/holdOwnLeg") ? { callLegId: "L1" } : {} });
    try {
        assert.deepEqual(call.hostRoutes(), [], "no routes before the host tells them");
        call.setHostAudio({ route: "earpiece", routes: ["earpiece", "speaker", "bluetooth"] });
        assert.deepEqual(call.hostRoutes(), ["earpiece", "speaker", "bluetooth"]);
        assert.equal(await call.chooseHostRoute("speaker"), true);
        assert.deepEqual(routes, ["speaker"]);
        assert.equal(state.hostAudio.route, "speaker");
        call.setHostAudio({ route: "earpiece", routes: ["earpiece"] });
        assert.deepEqual(call.hostRoutes(), [], "one route: nothing to choose");
        call.setHostPip(true);
        assert.equal(state.hostPip, true);
        call.setHostPip(false);
        // Telecom holds the call this page is in: the page holds it, and says so back
        Object.assign(state, { current: "C1", legId: "L1", phase: "connected" });
        await call.hostHold("C1", true);
        assert.deepEqual(state.held && state.held.callSessionId, "C1");
        assert.ok(told.includes("C1:held"));
        // another call's hold: nothing
        assert.equal(await call.hostHold("C9", true), null);
        // the held call left from its banner: the native call on hold ends too
        await call.leaveHeld();
        assert.ok(told.includes("C1:left"));
    } finally {
        moqui.request = request;
        window.moquiDesktop = host;
        reset();
        Object.assign(state, { hostAudio: null, hostPip: false });
    }
});

// The microphone refused at the Answer on the phone, or a computer with none: the page still joins, to hear and see
test("who joins an encrypted call to listen offers no RED, which the media server would send every voice in and no page could decrypt", async () => {
    reset();
    const prior = { keys: moqui.callKeys, send: call.send, pc: call.pc, vm: call.vm };
    const frames = [];
    moqui.callKeys = { state: { active: true, callSessionId: "RED1" }, attachSender() {}, attachReceiver() {} };
    Object.assign(call, { send: (frame) => frames.push(frame), vm: null });
    Object.assign(state, { current: "RED1", legId: "L1", phase: "joining", listenOnly: true, calls: { RED1: view("RED1", { e2ee: true }) } });
    try {
        await call.connectWith(null, []);
        const join = frames.find((frame) => frame.rtc === "join");
        assert.ok(/m=audio/.test(join.sdp) && !/ red\/48000/i.test(join.sdp), join.sdp);
        moqui.callKeys.state.callSessionId = "another";
        state.calls.RED1 = view("RED1");
        frames.length = 0;
        await call.connectWith(null, []);
        assert.ok(/ red\/48000/i.test(frames.find((frame) => frame.rtc === "join").sdp), "a plain call's has it");
    } finally {
        if (call.pc) call.pc.close();
        moqui.callKeys = prior.keys;
        Object.assign(call, { send: prior.send, pc: prior.pc, vm: prior.vm });
        reset();
    }
});

test("a page with no microphone and no camera still offers a connection and joins", async () => {
    reset();
    const send = call.send, frames = [];
    call.send = (frame) => frames.push(frame);
    try {
        Object.assign(state, { current: "C1", legId: "L1", phase: "joining", calls: { C1: view("C1") } });
        await call.connectWith(null, []);
        const join = frames.find((frame) => frame.rtc === "join");
        assert.ok(join, "joined");
        assert.match(join.sdp, /^m=audio /m);
        assert.match(join.sdp, /^a=inactive/m);
    } finally {
        call.send = send;
        if (call.pc) call.pc.close();
        call.pc = call.unsubscribe = null;
        reset();
    }
});

// Review findings of phase 4's Android part: a held call that ends or moves tells the app; Telecom's hold of the call
// this page is in, with another on hold, is refused; a hold on its way answers once; Telecom's mute; joined with its name
test("the app's native calls: a held call gone tells the app, one hold at a time, Telecom's mute, joined with its name", async () => {
    reset();
    const host = window.moquiDesktop;
    const told = [];
    let holds = 0;
    let release = null;
    window.moquiDesktop = { callState: (id, what, name) => { told.push(id + ":" + what + (name ? ":" + name : "")); return Promise.resolve(); } };
    const request = moqui.request;
    moqui.request = (url) => {
        if (url.endsWith("/holdOwnLeg")) {
            holds++;
            return new Promise((resolve) => { release = () => resolve({ json: { callLegId: "L1" } }); });
        }
        return Promise.resolve({ json: {} });
    };
    const toggles = [];
    const toggleMute = call.toggleMute;
    call.toggleMute = () => { toggles.push(true); state.muted = !state.muted; };
    try {
        // a hold on its way: Telecom's and the page's at once are one
        Object.assign(state, { current: "C1", legId: "L1", phase: "connected" });
        const first = call.hold();
        const second = call.hostHold("C1", true);
        assert.equal(holds, 1, "one hold asked");
        release();
        assert.deepEqual([(await first).callSessionId, (await second).callSessionId], ["C1", "C1"]);
        // another call in, with C1 on hold: Telecom's hold of it is refused (C1 stays the held one)
        Object.assign(state, { current: "C2", legId: "L2" });
        assert.equal(await call.hostHold("C2", true), null);
        assert.equal(state.held.callSessionId, "C1");
        // the held call ends on the server: the app hears it left
        call.receive({ topic: "chatUser:ann", message: { kind: "call", action: "ended", callSessionId: "C1" } });
        assert.equal(state.held, null);
        assert.ok(told.includes("C1:left"), told.join(" "));
        // a held leg moved to another device: left too
        state.held = { callSessionId: "C3", legId: "L3", video: false, name: "" };
        call.movedElsewhere("C3", ["L3"]);
        assert.ok(told.includes("C3:left"));
        // Telecom's mute: the microphone follows, once
        state.muted = false;
        call.setHostMute(true);
        call.setHostMute(true);
        assert.equal(toggles.length, 1);
        // joined goes with the call's name, then its kind once joined is told
        state.calls.C2 = { callSessionId: "C2", participants: [{ userId: "bob", displayName: "Bob" }], roomName: "Ops" };
        let joinedDone = null;
        const order = [];
        window.moquiDesktop = { callState: (id, what, name, leg) => {
            order.push(what + (name ? ":" + name : "") + (leg ? ":" + leg : ""));
            return what === "joined" ? new Promise((resolve) => { joinedDone = resolve; }) : Promise.resolve();
        } };
        const told2 = call.tellJoined("C2", "video");
        await Promise.resolve();
        assert.deepEqual(order, ["joined:Ops:L2"], "the page's leg with it; the kind waits for joined");
        joinedDone();
        await told2;
        assert.deepEqual(order, ["joined:Ops:L2", "video"]);
        delete state.calls.C2;
        // the call screen's token: each mount a newer one
        assert.ok(Number(call.screenToken()) < Number(call.screenToken()));
        // a hold that never settles gives up, and the next ask is not stuck on it
        const wait = call.HOLD_WAIT_MS;
        call.HOLD_WAIT_MS = 20;
        moqui.request = () => new Promise(() => {});
        Object.assign(state, { current: "C5", legId: "L5", phase: "connected", held: null });
        assert.equal(await call.hold(), null);
        assert.equal(call.holding, null);
        call.HOLD_WAIT_MS = wait;
    } finally {
        moqui.request = request;
        call.toggleMute = toggleMute;
        window.moquiDesktop = host;
        reset();
        Object.assign(state, { muted: false, hostAudio: null, hostPip: false });
        call.holding = null;
    }
});

test("push-to-talk: the microphone is on only while held, with a tail; Space in the call's view, never in a field; no mute frame per press; the desktop app hears it and asks", async () => {
    reset();
    const host = window.moquiDesktop;
    const send = call.send;
    const settings = Object.assign({}, state.settings);
    const frames = [];
    const statuses = [];
    const tick = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    call.send = (frame) => frames.push(frame);
    window.moquiDesktop = { callStatus: (id, status) => { statuses.push(Object.assign({ id }, status)); return Promise.resolve(); } };
    const tail = call.TALK_TAIL_MS;
    call.TALK_TAIL_MS = 10;
    const mic = stream("audio");
    const on = () => mic.getAudioTracks()[0].enabled;
    const key = (type, target, extra) => {
        const event = new KeyboardEvent(type, Object.assign({ key: " ", code: "Space", bubbles: true, cancelable: true }, extra || {}));
        target.dispatchEvent(event);
        return event.defaultPrevented;
    };
    const view = document.createElement("div");
    view.setAttribute("data-call-keys", "");
    const field = document.createElement("input");
    view.appendChild(field);
    const outside = document.createElement("button");
    document.body.append(view, outside);
    try {
        Object.assign(state, { current: "C1", legId: "L1", phase: "connected", localStream: mic, startedAt: 1700000000000 });
        // turned on in the call: unmuted, the microphone off until held (one mute frame for the change)
        call.saveSettings({ pushToTalk: true });
        assert.equal(state.muted, false);
        assert.equal(on(), false);
        assert.deepEqual(frames.map((f) => f.audioMuted), [false]);
        call.talkDown();
        assert.equal(on(), true);
        assert.equal(state.talking, true);
        call.talkUp();
        assert.equal(on(), true, "the tail keeps it on a moment");
        await tick(30);
        assert.equal(on(), false);
        assert.equal(state.talking, false);
        // a press again within the tail keeps it on
        call.talkDown();
        call.talkUp();
        call.talkDown();
        await tick(30);
        assert.equal(on(), true);
        call.talkUp();
        await tick(30);
        assert.equal(frames.length, 1, "no mute frame per press");
        // Space in the call's view and on the page talks; in a field, outside the call's view, or with a modifier it is the page's
        assert.ok(key("keydown", view));
        assert.equal(on(), true);
        assert.ok(key("keyup", view));
        await tick(30);
        assert.equal(on(), false);
        assert.ok(!key("keydown", field), "a field");
        assert.ok(!key("keydown", outside), "outside the call's view");
        assert.ok(!key("keydown", view, { ctrlKey: true }), "with a modifier");
        assert.equal(on(), false);
        // a window left with the key down lets it go
        key("keydown", document.body);
        window.dispatchEvent(new Event("blur"));
        await tick(30);
        assert.equal(on(), false);
        // a mute from elsewhere is let go by holding to talk
        call.toggleMute();
        assert.equal(state.muted, true);
        call.talkDown();
        assert.equal(state.muted, false);
        assert.equal(on(), true);
        call.talkUp();
        await tick(30);
        // the desktop app heard each change of the microphone, once each, with the call's start
        const last = statuses[statuses.length - 1];
        assert.deepEqual(last, { id: "C1", muted: false, pushToTalk: true, talking: false, speaker: "", since: 1700000000000 });
        assert.ok(statuses.some((s) => s.talking), "talking told");
        for (let i = 1; i < statuses.length; i++) assert.ok(JSON.stringify(statuses[i]) !== JSON.stringify(statuses[i - 1]), "each told once");
        // its key and its mini window ask for what the call's buttons do
        call.hostAction("talk-down");
        assert.equal(on(), true);
        call.hostAction("talk-up");
        await tick(30);
        assert.equal(on(), false);
        call.hostAction("bogus");
        // turned off in the call: the microphone stays off, muted, until the user unmutes
        call.saveSettings({ pushToTalk: false });
        assert.equal(state.muted, true);
        assert.equal(on(), false);
        call.hostAction("mute");
        assert.equal(state.muted, true);
        call.hostAction("unmute");
        assert.equal(state.muted, false);
        assert.equal(on(), true);
        call.hostAction("toggle");
        assert.equal(state.muted, true);
        // a guest has no push-to-talk
        call.guest = { close() {} };
        state.settings.pushToTalk = true;
        assert.equal(call.pushToTalk(), false);
        call.guest = null;
    } finally {
        call.send = send;
        call.TALK_TAIL_MS = tail;
        window.moquiDesktop = host;
        view.remove();
        outside.remove();
        reset();
        call.saveSettings(settings);
        Object.assign(state, { muted: false, talking: false, talkHint: false });
        call.toldStatus = null;
    }
});

test("the stage owner alone can capture, and takeover ends both share tracks", async () => {
    reset();
    const frames = [];
    const oldSend = call.send, oldPc = call.pc, oldConfirm = moqui.confirmAction;
    const devices = navigator.mediaDevices;
    const oldCapture = devices.getDisplayMedia;
    const live = stream("video","audio");
    let stopped = 0, options;
    live.getTracks().forEach(track => {track.stop=() => {stopped++;};});
    const senders = [];
    call.pc = {
        createOffer: async () => ({type:"offer",sdp:"test"}),
        setLocalDescription: async function(offer) {this.localDescription=offer;},
        addTransceiver(track) {
            const sender={track,replaceTrack(next) {this.track=next;return Promise.resolve();}};
            senders.push(sender);
            return {sender,mid:String(senders.length),direction:"sendonly"};
        }
    };
    const stage = (leg, revision) => call.handleFrame({rtc:"stage",callSessionId:"ST",revision,shareModeEnumId:"CsmAnyone",
        stage:{kind:leg?"screen":null,callLegId:leg,requests:[]}});
    try {
        Object.assign(state,{current:"ST",legId:"ME",stageRevision:-1,shareMode:"CsmAnyone",sharing:false});
        call.chain = Promise.resolve();
        call.send = frame => frames.push(frame);
        devices.getDisplayMedia = async opts => { options=opts;return live; };
        stage("OTHER",1);
        assert.equal(await call.shareScreen("window",false),false);
        assert.equal(options,undefined);
        moqui.confirmAction=async () => false;
        await call.requestPresentation();
        assert.equal(frames.length,0);
        moqui.confirmAction=async () => true;
        await call.requestPresentation();
        assert.equal(frames[0].action,"take");
        assert.equal(frames[0].previousLegId,"OTHER");
        stage("ME",2);
        assert.equal(await call.shareScreen("window",true),true);
        assert.equal(options.audio,true);
        assert.equal(options.systemAudio,"exclude");
        assert.equal(options.video.frameRate.ideal,30);
        assert.equal(live.getVideoTracks()[0].contentHint,"motion");
        assert.deepEqual(frames.filter(f=>f.rtc==="publish").map(f=>f.source),["screen","screenAudio"]);
        stage("OTHER",1);
        assert.equal(state.sharing,true,"stale stage ignored");
        stage(null,3);
        await new Promise(resolve=>setTimeout(resolve,0));
        assert.equal(state.sharing,false);
        assert.equal(stopped,2);
        assert.ok(senders.every(sender=>sender.track===null));
        assert.equal(frames.some(f=>f.action==="stop"),false,"server already ended the stage");
    } finally {
        call.send=oldSend; call.pc=oldPc; moqui.confirmAction=oldConfirm; devices.getDisplayMedia=oldCapture;
        call.screenTx=call.screenAudioTx=call.screenStream=null;
        Object.assign(state,{stage:{kind:null,callLegId:null,requests:[]},stageRevision:-1});
        reset();
    }
});

test("another's snapshot asks the presenter first, and the one taken over is told who took the stage", async () => {
    reset();
    const prior = {confirm: moqui.confirmAction, notify: moqui.notifyMessages, snapshot: call.snapshotBoard, nameOf: call.nameOf};
    const asked = [], told = [];
    let snapped = 0;
    const preview = document.createElement("div");
    preview.className = "m-present-preview";
    preview.append(document.createElement("video"));
    document.body.append(preview);
    const settle = () => new Promise(resolve => setTimeout(resolve, 0));
    try {
        Object.assign(state, {current: "SN", legId: "ME", stageRevision: -1, shareMode: "CsmAnyone", sharing: false});
        call.nameOf = leg => leg === "BOB" ? "Bob" : leg;
        moqui.notifyMessages = list => told.push(...list.map(m => m.message));
        call.snapshotBoard = async () => { snapped++; };
        call.stageFrame({rtc: "stage", callSessionId: "SN", revision: 1, shareModeEnumId: "CsmAnyone",
            stage: {kind: "screen", callLegId: "ME", inkEpoch: 5, requests: []}});
        moqui.confirmAction = async text => { asked.push(text); return false; };
        call.inkFrame({rtc: "ink", action: "snapshot", from: "BOB", inkEpoch: 5});
        await settle();
        assert.equal(asked.length, 1);
        assert.ok(asked[0].includes("Bob"), asked[0]);
        assert.equal(snapped, 0, "declined: no board replaces the share");
        moqui.confirmAction = async text => { asked.push(text); return true; };
        call.inkFrame({rtc: "ink", action: "snapshot", from: "BOB", inkEpoch: 5});
        await settle();
        assert.equal(snapped, 1);
        call.inkFrame({rtc: "ink", action: "snapshot", from: "ME", inkEpoch: 5});
        await settle();
        assert.equal(asked.length, 2, "the presenter's own snapshot asks nothing");
        assert.equal(snapped, 2);
        call.stageFrame({rtc: "stage", callSessionId: "SN", revision: 2, shareModeEnumId: "CsmAnyone",
            stage: {kind: "screen", callLegId: "BOB", inkEpoch: 6, requests: []}});
        assert.deepEqual(told, ["Bob took over the stage"]);
    } finally {
        moqui.confirmAction = prior.confirm; moqui.notifyMessages = prior.notify;
        call.snapshotBoard = prior.snapshot; call.nameOf = prior.nameOf;
        preview.remove();
        Object.assign(state, {stage: {kind: null, callLegId: null, requests: []}, stageRevision: -1});
        reset();
    }
});

test("captions that stopped for somebody's account without AI say so once; turned off by a person they say nothing", async () => {
    const prior = { request: call.request, notify: moqui.notifyMessages };
    const tick = () => new Promise((resolve) => setTimeout(resolve, 5));
    const told = [];
    let reasonCode = "guardedInCall";
    const stopped = (stoppedReason) => call.receive({ message: { kind: "call", action: "captions", callSessionId: "C1",
        captions: Object.assign({ allowed: false, on: false }, stoppedReason ? { stoppedReason } : {}) } });
    moqui.notifyMessages = (list) => told.push(...list.map((one) => one.message));
    call.request = () => Promise.resolve({ reasonCode, captions: { allowed: false, on: false } });
    try {
        reset();
        Object.assign(state, { current: "C1", legId: "L1", phase: "connected" });
        // the media node's frame comes before the signal, or after it, or the page only finds them off as it asks
        for (const [at, how] of [["frame", "signal"], ["signal", "frame"], ["asked"]].entries()) {
            Object.assign(state.captions, { on: true, allowed: true });
            for (const one of how) {
                if (one === "frame") call.onCaption({ rtc: "captions", state: "off" });
                else if (one === "signal") stopped("guardedInCall");
                else await call.loadCaptions("C1");
            }
            await tick();
            assert.deepEqual([how, state.captions.on, state.captions.allowed, told.length], [how, false, false, at + 1]);
            assert.ok(told[at].includes("account without AI"));
        }
        await call.loadCaptions("C1");
        assert.equal(told.length, 3);
        reasonCode = null;
        state.captions.on = true;
        stopped(null);
        await tick();
        assert.deepEqual([state.captions.on, told.length], [false, 3]);
    } finally {
        call.request = prior.request;
        moqui.notifyMessages = prior.notify;
        reset();
    }
});

test("an older view of a call that comes after a newer one is not taken: who joined meanwhile stays in it", () => {
    const { call } = moqui, { state } = call;
    const view = (revision, ...names) => ({ callSessionId: "OV", status: "active", startedDate: 1000, revision,
        participants: names.map((name) => ({ userId: name, displayName: name, inCall: true, legs: [{ callLegId: "L" + name, status: "answered" }] })) });
    const names = () => state.calls.OV.participants.map((p) => p.displayName).join();
    try {
        call.remember(view(1, "Ann"));
        call.receive({ message: JSON.stringify({ kind: "call", action: "joined", callSessionId: "OV", call: view(2, "Ann", "Bob") }) });
        // the answer of a request from before Bob joined
        call.remember(view(1, "Ann"));
        assert.equal(names(), "Ann,Bob");
        // a stage frame moves the revision of the view and not which view it is
        state.current = "OV";
        call.stageFrame({ rtc: "stage", callSessionId: "OV", revision: 4, shareModeEnumId: "CsmAnyone", stage: { kind: null, callLegId: null, requests: [] } });
        call.remember(view(3, "Ann", "Bob", "Cy"));
        assert.equal(names(), "Ann,Bob,Cy");
        call.remember(view(3, "Ann", "Bob"));
        assert.equal(names(), "Ann,Bob", "the same revision again is taken: not all that is told moves it");
        // the data of the server was made anew under the open page, and its ids begin again
        call.remember({ ...view(1, "Dot"), startedDate: 2000 });
        assert.equal(names(), "Dot");
    } finally {
        state.current = null;
        state.stageRevision = -1;
        delete state.calls.OV;
        call.taken.clear();
    }
});

test("a stage change moves the call's revision with no new view: the call's actions send the revision it moved to", async () => {
    reset();
    try {
        Object.assign(state, {current: "SR", legId: "ME", stageRevision: -1, shareMode: "CsmAnyone", sharing: false});
        state.calls.SR = {callSessionId: "SR", revision: 30, participants: []};
        call.stageFrame({rtc: "stage", callSessionId: "SR", revision: 32, shareModeEnumId: "CsmAnyone",
            stage: {kind: "screen", callLegId: "BOB", requests: []}});
        assert.equal(state.calls.SR.revision, 32, "Add person, transfer, hold and merge are not refused as stale");
        call.stageFrame({rtc: "stage", callSessionId: "SR", revision: 31, shareModeEnumId: "CsmAnyone",
            stage: {kind: "screen", callLegId: "BOB", requests: []}});
        assert.equal(state.calls.SR.revision, 32, "an older stage frame does not move it back");
    } finally {
        delete state.calls.SR;
        Object.assign(state, {stage: {kind: null, callLegId: null, requests: []}, stageRevision: -1});
        reset();
    }
});

test("in the macOS app the share asks for the source picked in the app's list by its desktop media id", async () => {
    const host = window.moquiDesktop, quasar = window.Quasar;
    const chosen = [], asked = [];
    let pick = "window:7:0";
    try {
        window.moquiDesktop = {
            captureSources: async () => [{id: "screen:1:0", screen: true, name: "Screen 1"}, {id: "window:7:0", screen: false, name: "Notes: Plan"}],
            captureChoose: async (id) => { chosen.push(id); return {id, bounds: {x: 0, y: 0, width: 800, height: 600}}; }
        };
        window.Quasar = Object.assign({}, quasar, {Dialog: {create(options) {
            asked.push(options.options.items.map(i => i.value));
            const dialog = {onOk(fn) { if (pick) fn(pick); return dialog; }, onCancel(fn) { if (!pick) fn(); return dialog; }, onDismiss() { return dialog; }};
            return dialog;
        }}});
        const media = {getDisplayMedia: async () => { throw new Error("the browser picker is not used"); },
            getUserMedia: async (constraints) => ({constraints})};
        const got = await call.displayMedia(media, {}, "window", false);
        assert.deepEqual(chosen, ["window:7:0"]);
        assert.deepEqual(asked[0], ["screen:1:0", "window:7:0"]);
        assert.equal(got.constraints.video.mandatory.chromeMediaSource, "desktop");
        assert.equal(got.constraints.video.mandatory.chromeMediaSourceId, "window:7:0");
        assert.equal(call.captureSource.bounds.width, 800);
        await call.displayMedia(media, {}, "tab", true);
        assert.deepEqual(asked[1], ["screen:1:0"], "this tab offers the screens only");
        pick = null;
        let refused = null;
        try { await call.displayMedia(media, {}, "window", false); } catch (error) { refused = error.name; }
        assert.equal(refused, "NotAllowedError", "cancelled as the browser's picker is");
    } finally {
        window.moquiDesktop = host; window.Quasar = quasar; call.captureSource = null;
    }
});

test("the presenter sends navigation once and locates changes within the same screen", async()=>{
    const prior={followPath:call.followPath,followPage:call.followPage,send:call.send,guest:call.guest};
    const sent=[];
    let path="/qapps/BasicComms/Chat";
    const queue=async()=>{call.queueFollow(0);await new Promise(resolve=>setTimeout(resolve,5));};
    try {
        call.followReset();
        Object.assign(state,{current:"FOLLOW",legId:"ME",stage:{kind:"follow",callLegId:"ME"}});
        call.guest=null;call.send=frame=>sent.push(frame);
        call.followPath=()=>({path,params:{}});
        call.followPage=()=>document.body;
        await queue();
        call.followPointer={id:"target",x:0.5,y:0.5};
        await queue();await queue();
        path="/qapps/BasicComms/Home";
        await queue();
        assert.deepEqual(sent.map(frame=>frame.action),["navigate","locate","navigate"]);
        assert.deepEqual(sent[1].pointer,call.followPointer);
    } finally {
        call.followReset();Object.assign(call,prior);reset();state.stage={kind:null,callLegId:null,requests:[]};
    }
});

test("a presenter's page sends what the server keeps, a follower with unsaved work pauses, and refused follow frames stay quiet", async()=>{
    // the vectors rtc/follow.rs tests too: one rule on both sides
    const vectors=await (await fetch("/files/component/webroot/test/client/pages/follow-vectors.json")).json();
    for(const {path,ok} of vectors.paths)assert.equal(call.followPath(path)!==null,ok,"path "+path);
    for(const {name,ok} of vectors.names)
        assert.equal(call.followPath("/qapps/A?"+encodeURIComponent(name)+"=v")?.params[name]==="v",ok,"parameter "+name);
    for(const {value,ok} of vectors.values)
        assert.equal(call.followPath("/qapps/A?xId="+encodeURIComponent(value))?.params.xId===value,ok,"value "+value);

    const prior={vm:call.vm,send:call.send,fetch:window.fetch,guest:call.guest,forms:moqui.screenForms,pc:call.pc};
    const navigations=[];
    try {
        call.followReset();
        Object.assign(state,{current:"FOLLOW",legId:"ME",stage:{kind:"follow",callLegId:"OWNER",followEpoch:"F"},error:null});
        call.guest=null;call.send=()=>{};call.vm={setUrl(url){navigations.push(url);},activeContainers:{}};
        window.fetch=async()=>new Response("{}",{status:200});
        call.followStart(state.stage);
        const next=path=>call.followFrame({rtc:"follow",action:"navigate",from:"OWNER",path,params:{},followEpoch:"F"});
        const form={hasFieldsChanged:true,$el:{isConnected:true}};
        moqui.screenForms=[form];
        await next("/qapps/BasicComms/Home");
        assert.deepEqual(navigations,[],"unsaved changes stay");
        assert.equal(state.following,false,"following is paused: Follow again");
        form.hasFieldsChanged=false;
        call.vm.activeContainers={Mine:{isShown:true,$options:{name:"mContainerDialog"}}};
        call.setFollowing(true);
        await next("/qapps/BasicComms/Home");
        assert.equal(state.following,false,"a dialog the follower opened stays too");
        call.vm.activeContainers={};
        call.setFollowing(true);
        await next("/qapps/BasicComms/Home");
        assert.deepEqual(navigations,["/qapps/BasicComms/Home"]);
        call.pc={};
        call.handleFrame({rtc:"error",callSessionId:"FOLLOW",code:"followRate",message:"Screen updates are arriving too quickly",follow:true});
        assert.equal(state.error,null,"no raw follow refusal for the person");
    } finally {
        call.followReset();reset();state.stage={kind:null,callLegId:null,requests:[]};state.error=null;
        call.vm=prior.vm;call.send=prior.send;call.guest=prior.guest;window.fetch=prior.fetch;moqui.screenForms=prior.forms;call.pc=prior.pc;
    }
});

test("screen followers confirm their own access before navigation and can pause and catch up", async()=>{
    const prior={vm:call.vm,send:call.send,fetch:window.fetch,guest:call.guest};
    const sent=[],navigations=[],reads=[];
    try {
        call.followReset();
        Object.assign(state,{current:"FOLLOW",legId:"ME",stage:{kind:"follow",callLegId:"OWNER",followEpoch:"F"}});
        call.guest=null;call.vm={setUrl(url){navigations.push(url);call.followLocalNav();},activeContainers:{}};
        call.send=f=>sent.push(f);
        window.fetch=async(url,opts)=>{
            reads.push([url,opts.credentials]);
            return new Response("{}",{
                status:url.includes("wikiPageId=SECRET") && url.includes("/board?")?404:200});
        };
        const next=(path,params)=>call.followFrame({rtc:"follow",action:"navigate",from:"OWNER",path,params,followEpoch:"F"});
        call.followStart(state.stage);
        assert.equal(sent.at(-1).action,"catchUp");
        await next("/qapps/BasicComms/Home",{formValue:"hidden",sessionId:"discard"});
        assert.deepEqual(navigations,["/qapps/BasicComms/Home"]);
        await next("/qapps/BasicComms/Boards/Board",{wikiPageId:"SECRET"});
        assert.equal(state.followDenied,true);assert.equal(navigations.length,1);
        assert.deepEqual(reads.at(-1),["/apps/BasicComms/Boards/Board/board?wikiPageId=SECRET","same-origin"]);
        await next("/qapps/BasicComms/Chat",{chatRoomId:"private"});
        assert.equal(state.followDenied,true);assert.equal(navigations.length,1);
        assert.deepEqual(reads.at(-1),["/apps/BasicComms/Chat/room?chatRoomId=private","same-origin"]);
        call.followLocalNav();assert.equal(state.following,false);
        await next("/qapps/BasicComms/Calls",{});assert.equal(navigations.length,1);
        call.setFollowing(true);assert.equal(sent.at(-1).action,"catchUp");
        await next("/qapps/BasicComms/Calls",{});assert.equal(navigations.at(-1),"/qapps/BasicComms/Calls");
        await next("/apps/BasicComms/Home",{});
        assert.equal(navigations.at(-1),"/apps/BasicComms/Home");
        assert.deepEqual(reads.at(-1),["/apps/BasicComms/Home.qvt","same-origin"]);
        await next("/apps/BasicComms/Calls/Call",{callSessionId:"secret-record",sessionId:"drop"});
        assert.equal(state.followDenied,true);assert.equal(navigations.length,3);
        assert.deepEqual(reads.at(-1),["/apps/BasicComms/Calls/callState?callSessionId=secret-record","same-origin"]);
        const mount=document.createElement("div");mount.id="m-canvas";document.body.append(mount);
        try {
            mount.innerHTML='<main class="q-page"><div class="m-container-box" id="HomeRooms"></div><div class="m-container-box" id="HomeShortcuts"></div></main>';
            const section=mount.querySelector("#HomeShortcuts");
            for(const [el,y] of [[mount.firstChild,0],[mount.querySelector("#HomeRooms"),-60],[section,0]]){
                el.getBoundingClientRect=()=>({top:y,bottom:y+20});el.getClientRects=()=>[el.getBoundingClientRect()];
            }
            assert.equal(call.visibleSection(mount.firstChild),"HomeShortcuts");
            state.followDenied=false;let applied=0;
            section.scrollIntoView=()=>++applied;
            call.followLatest={section:"HomeShortcuts"};call.followLocate();call.followLocate();
            assert.equal(applied,1);
            const replacement=section.cloneNode(true);replacement.scrollIntoView=()=>++applied;section.replaceWith(replacement);
            await new Promise(r=>setTimeout(r,30));assert.equal(applied,2);
        }finally{mount.remove();}
        call.guest={};await next("/qapps/BasicComms/Chat",{chatRoomId:"room"});assert.equal(navigations.length,3);
        // On late admission the SFU can replay a MID either before or after Chrome fires ontrack.
        const canvas=document.createElement("canvas"), video=canvas.captureStream().getVideoTracks()[0],pc=call.pc;
        try {
            call.pc={};call.tracks={};call.trackSources={};state.remotes={};
            Object.defineProperty(video,"id",{value:"OWNER2"});
            const replay=()=>call.handleFrame({rtc:"track",callSessionId:"FOLLOW",callLegId:"OWNER",mid:"2",kind:"video",source:"screen",open:true});
            const track=()=>call.onTrack({track:video,streams:[{id:"OWNER"}]});
            replay();track();assert.equal(state.remotes.OWNER.screen.getVideoTracks()[0],video);
            call.tracks={};call.trackSources={};state.remotes={};
            track();assert.equal(state.remotes.OWNER.screen,null);replay();
            assert.equal(state.remotes.OWNER.screen.getVideoTracks()[0],video);
        }finally{video.stop();call.pc=pc;}

    } finally {
        call.followReset();reset();state.stage={kind:null,callLegId:null,requests:[]};
        call.vm=prior.vm;call.send=prior.send;call.guest=prior.guest;window.fetch=prior.fetch;
    }
});

test("the mobile app's native share: its screen leg's frames go to the app, the stage publishes it, another stage ends it; never in an encrypted call", async () => {
    reset();
    const frames = [], asked = [];
    const devices = navigator.mediaDevices;
    const prior = {send:call.send, pc:call.pc, request:call.request, host:window.moquiDesktop, capture:devices.getDisplayMedia,
        handle:call.handleFrame, toRelay:call.toRelay, direct:call.direct, confirm:moqui.confirmAction};
    let handled = 0, stopped = 0;
    window.moquiDesktop = {
        screenStart: async () => { asked.push("start"); return true; },
        screenStatus: async () => ({leg:{state:"none"}, capture:{state:"sharing"}}),
        screenOffer: async () => "v=0\r\na=mid:sv\r\na=sendonly\r\n",
        screenAnswer: async (sdp) => { asked.push("answer:" + sdp); },
        screenRemoteOffer: async (sdp) => "answer to " + sdp,
        screenStop: async () => { stopped++; },
    };
    const view = (e2ee) => ({callSessionId:"NS", status:"active", kind:"group", e2ee, participants:[
        {userId:"ann", displayName:"Ann", legs:[{callLegId:"ME", type:"web", status:"answered"}, {callLegId:"SCR", type:"screen", screenOfLegId:"ME"}]},
        {userId:"bob", displayName:"Bob", legs:[{callLegId:"BOB", type:"web", status:"answered"}]}]});
    try {
        devices.getDisplayMedia = undefined;
        Object.assign(state, {current:"NS", legId:"ME", phase:"connected", stageRevision:-1, shareMode:"CsmAnyone", sharing:false, calls:{NS:view(true)}});
        call.pc = {};
        call.direct = null;
        call.chain = Promise.resolve();
        call.send = (frame) => frames.push(frame);
        call.handleFrame = () => { handled++; return null; };
        call.request = async (name, params) => (name === "addScreenLeg" && params.callLegId === "ME" ? {callLegId:"SCR", screenOfLegId:"ME"} : {});
        assert.equal(call.nativeShareSupported(), true, "the app's WebView has no getDisplayMedia");
        assert.equal(await call.shareNative(), false, "an encrypted call");
        assert.ok(/end-to-end encrypted/.test(state.error));
        assert.equal(asked.length, 0);
        state.error = null;
        state.calls = {NS:view(false)};
        assert.equal(await call.shareNative(), true);
        assert.deepEqual(frames.map((f) => [f.rtc, f.callLegId]), [["join", "SCR"]]);
        assert.equal(state.screenLegId, "SCR");
        // the screen leg's frames are the app's: its answer, the media server's offer; never the page's connection
        call.onFrame({rtc:"joined", callSessionId:"NS", callLegId:"SCR", sdp:"the answer"});
        call.onFrame({rtc:"offer", callSessionId:"NS", callLegId:"SCR", offerId:7, sdp:"o"});
        call.onFrame({rtc:"track", callSessionId:"NS", callLegId:"BOB", to:"ME", mid:"1", kind:"audio", source:"microphone", open:true});
        await call.chain;
        assert.equal(handled, 1, "only the page's own frame reaches its connection");
        assert.ok(asked.includes("answer:the answer"));
        const ask = frames.find((f) => f.rtc === "stage");
        assert.deepEqual([ask.action, ask.kind, ask.callLegId], ["ask", "screen", "SCR"]);
        assert.deepEqual(frames.find((f) => f.rtc === "answer"), {rtc:"answer", callSessionId:"NS", callLegId:"SCR", offerId:7, sdp:"answer to o"});
        // the stage names the screen leg: its video is published as the screen, and the screen leg is no tile of its own
        call.stageFrame({rtc:"stage", callSessionId:"NS", revision:1, shareModeEnumId:"CsmAnyone", stage:{kind:"screen", callLegId:"SCR", requests:[]}});
        assert.deepEqual(frames.filter((f) => f.rtc === "publish").map((f) => [f.callLegId, f.mid, f.source]), [["SCR", "sv", "screen"]]);
        assert.equal(call.isScreenLeg("SCR"), true);
        assert.equal(call.isScreenLeg("BOB"), false);
        assert.equal(state.sharing, true);
        // another takes the stage: the share ends, its leg leaves, the app stops
        call.stageFrame({rtc:"stage", callSessionId:"NS", revision:2, shareModeEnumId:"CsmAnyone", stage:{kind:"screen", callLegId:"BOB", requests:[]}});
        await new Promise((resolve) => setTimeout(resolve, 0));
        assert.deepEqual(frames.filter((f) => f.rtc === "leave").map((f) => f.callLegId), ["SCR"]);
        assert.equal(stopped, 1);
        assert.equal(state.sharing, false);
        assert.equal(state.screenLegId, null);
        // a late frame of the ended screen leg still never reaches the page's connection
        call.onFrame({rtc:"offer", callSessionId:"NS", callLegId:"SCR", offerId:8, sdp:"late"});
        await call.chain;
        assert.equal(handled, 1);
        // on the direct path the call moves to the media server first
        let moved = null;
        call.toRelay = async (reason) => { moved = reason; };
        moqui.confirmAction = async () => true;
        call.direct = {};
        assert.equal(await call.shareNative(), false);
        assert.equal(moved, "share");
        assert.equal(call.afterRelayNative, "NS");
    } finally {
        Object.assign(call, {send:prior.send, pc:prior.pc, request:prior.request, handleFrame:prior.handle, toRelay:prior.toRelay, direct:prior.direct,
            native:null, afterRelayNative:null, screenLegIds:[]});
        window.moquiDesktop = prior.host;
        moqui.confirmAction = prior.confirm;
        devices.getDisplayMedia = prior.capture;
        Object.assign(state, {stage:{kind:null, callLegId:null, requests:[]}, stageRevision:-1, screenLegId:null, sharing:false, error:null});
        reset();
    }
});


// OWASP ASVS 3.7.5 (docs/security/Browser-Features.md): the media of an encrypted call never goes out in the clear instead
test("a browser that cannot encrypt call media is told why, and asks for no encrypted call", async () => {
    const prior = {transform: window.RTCRtpScriptTransform, crypto: moqui.crypto, request: call.request, notify: moqui.notifyMessages};
    const asked = [], told = [];
    call.request = async (name, params) => { asked.push(name + " " + (params.cryptoDeviceId || "")); return {}; };
    moqui.notifyMessages = (_, errors) => told.push(errors);
    moqui.crypto = {ensureDevice: async () => ({deviceId: "DEV"})};
    try {
        window.RTCRtpScriptTransform = undefined;
        const refused = await call.requestWithDevice("startCall", {}, true, "EK");
        assert.equal(refused.reasonCode, "unsupportedClient");
        assert.match(refused.errors, /cannot encrypt call media/);
        assert.deepEqual(told, [refused.errors]);
        assert.deepEqual(asked, []);
        // the control: one that can asks with its device
        window.RTCRtpScriptTransform = function () {};
        await call.requestWithDevice("startCall", {}, true, "EK");
        assert.deepEqual(asked, ["startCall DEV"]);
    } finally {
        window.RTCRtpScriptTransform = prior.transform;
        moqui.crypto = prior.crypto;
        call.request = prior.request;
        moqui.notifyMessages = prior.notify;
        state.e2eeNotice = null;
    }
});

test("an encrypted call's native share: the app gets the screen leg's own keys after the others, never this page's device", async () => {
    const keys = moqui.callKeys;
    const prior = {crypto: moqui.crypto, host: window.moquiDesktop};
    const sends = [], delivered = [];
    moqui.crypto = {onToDevice: () => () => {}, devicesOf: async () => [],
        sendToDevices: async (targets, type, content) => { sends.push({targets, type, content}); return {sent: 1, devices: targets}; }};
    const roster = (bobGeneration, screen = true) => ({callSessionId:"EK", status:"active", participants:[
        {userId:"ann", legs:[{callLegId:"ME", status:"answered", deviceId:"DA", keyIndex:1, keyGeneration:1},
            ...(screen ? [{callLegId:"SCR", status:"answered", type:"screen", deviceId:"DA", keyIndex:3, keyGeneration:1}] : [])]},
        {userId:"bob", legs:[{callLegId:"BOB", status:"answered", deviceId:"DB", keyIndex:2, keyGeneration:bobGeneration}]}]});
    const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    try {
        keys.begin("EK", "ME");
        keys.onView(roster(1, false));
        await keys.rotate();
        sends.length = 0;
        keys.onView(roster(1));
        await keys.addSender("SCR", async (k) => { delivered.push({...k, at: sends.length}); });
        assert.equal(sends[0].content.callLegId, "SCR", "send the first screen key before replacing the existing page key");
        await wait(300);
        await keys.rotate();
        const own = sends.filter((s) => s.content.callLegId === "ME"), screen = sends.filter((s) => s.content.callLegId === "SCR");
        assert.ok(own.length >= 1 && screen.length >= 1, "a key of each of the page's senders");
        for (const s of sends) assert.deepEqual(s.targets, [{userId:"bob", deviceIds:["DB"]}], "only the others' devices");
        assert.equal(Math.floor(screen[0].content.kid / 65536), 3, "the screen leg's key index");
        assert.equal(delivered[0].kid, screen[0].content.kid);
        assert.equal(delivered[0].key, screen[0].content.key);
        assert.equal(delivered[0].useAfterMs, 0, "the first key at once");
        assert.ok(delivered[0].at >= sends.indexOf(screen[0]) + 1, "the app gets it after the others were sent it");
        // the roster changes: a new key of the screen leg, the next epoch, used a second on
        const before = delivered.length;
        keys.onView(roster(2));
        await wait(300);
        await keys.rotate();
        const next = delivered[before];
        assert.ok(next && next.kid > delivered[0].kid && next.useAfterMs === 1000, JSON.stringify(next));
        assert.notEqual(next.key, delivered[0].key);
        // the share ends: no more keys for it
        keys.dropSender("SCR");
        const after = delivered.length;
        await keys.rotate();
        assert.equal(delivered.length, after);
    } finally {
        keys.end();
        moqui.crypto = prior.crypto;
        window.moquiDesktop = prior.host;
    }
});

test("an encrypted call's native share asks for a sealed screen leg and gives the app its keys; an app without SFrame is refused", async () => {
    reset();
    const frames = [], calls = [];
    const prior = {send:call.send, pc:call.pc, request:call.request, host:window.moquiDesktop, capture:navigator.mediaDevices.getDisplayMedia,
        keys:moqui.callKeys, direct:call.direct};
    const host = {screenStart: async () => true, screenStatus: async () => ({leg:{}, capture:{state:"sharing"}}),
        screenOffer: async (sealed) => { calls.push(["offer", sealed]); return "v=0\r\na=mid:sv\r\n"; },
        screenStop: async () => { calls.push(["stop"]); }};
    try {
        navigator.mediaDevices.getDisplayMedia = undefined;
        Object.assign(state, {current:"EN", legId:"ME", phase:"connected", stageRevision:-1, sharing:false,
            calls:{EN:{callSessionId:"EN", status:"active", e2ee:true, participants:[]}}});
        call.pc = {};
        call.direct = null;
        call.send = (frame) => frames.push(frame);
        call.request = async (name, params) => { calls.push([name, params.sframe]); return {callLegId:"SCR", screenOfLegId:"ME"}; };
        let added = null;
        moqui.callKeys = {state:{active:true, callSessionId:"EN"}, addSender: (legId, deliver) => { added = {legId, deliver}; },
            dropSender: (legId) => calls.push(["drop", legId])};
        window.moquiDesktop = host;
        assert.equal(await call.shareNative(), false, "no screenKey: an app without SFrame");
        assert.ok(/end-to-end encrypted/.test(state.error));
        state.error = null;
        host.screenKey = async (k) => calls.push(["key", k.kid, k.useAfterMs]);
        assert.equal(await call.shareNative(), true);
        assert.deepEqual(calls.slice(0, 2), [["addScreenLeg", true], ["offer", true]]);
        assert.equal(added.legId, "SCR");
        await added.deliver({kid:196609, key:"AAAAAAAAAAAAAAAAAAAAAA==", useAfterMs:0});
        assert.deepEqual(calls.find((c) => c[0] === "key"), ["key", 196609, 0]);
        await call.endNative(true);
        assert.ok(calls.some((c) => c[0] === "drop" && c[1] === "SCR"), "its keys stop with the share");
        // a key the share's end overtook goes nowhere
        const n = calls.length;
        await added.deliver({kid:196610, key:"AAAAAAAAAAAAAAAAAAAAAA==", useAfterMs:1000});
        assert.equal(calls.length, n);
    } finally {
        Object.assign(call, {send:prior.send, pc:prior.pc, request:prior.request, direct:prior.direct, native:null, screenLegIds:[]});
        window.moquiDesktop = prior.host;
        moqui.callKeys = prior.keys;
        navigator.mediaDevices.getDisplayMedia = prior.capture;
        Object.assign(state, {screenLegId:null, sharing:false, error:null});
        reset();
    }
});

test("Assist talks with one person at a time: everyone sees with whom, and a host picks it", async () => {
    const prior = { request: call.request, pc: call.pc, toRelay: call.toRelay }, asked = [];
    try {
        reset();
        Object.assign(call, { pc: {}, toRelay() {} });
        Object.assign(state, { current: "AT", legId: "ME" });
        state.calls = { AT: { callSessionId: "AT", participants: [{ displayName: "Ann", legs: [{ callLegId: "L1", status: "answered" }] }] } };
        const event = (type, leg) => call.handleFrame({ rtc: "agent", callSessionId: "AT", leg: "AG", event: { type, leg } });
        call.handleFrame({ rtc: "captions", callSessionId: "AT", state: "on", provider: "here", local: true, assist: true, assistLive: true });
        assert.equal(state.captions.assistLive, true, "the notice");
        event("live.began", "L1");
        assert.equal(call.assistWithText(), "Assist talks with Ann now");
        event("live.ended", "ME");
        assert.equal(state.captions.assistWith, "L1", "that was another's");
        event("live.began", "ME");
        assert.equal(call.assistWithText(), "Assist listens to you now: just speak");
        event("live.ended", "ME");
        assert.equal(state.captions.assistWith, null);
        // off with Assist
        event("live.began", "L1");
        call.handleFrame({ rtc: "captions", callSessionId: "AT", state: "on", provider: "here", local: true });
        assert.equal(state.captions.assistWith, null);
        assert.equal(state.captions.assistLive, false);
        call.request = (name, params) => { asked.push([name, params]); return Promise.resolve({ captions: { on: true, assist: true, assistLive: true } }); };
        await call.toggleAssist(true);
        assert.deepEqual(asked, [["startCallAssist", { callSessionId: "AT", live: true }]]);
        assert.equal(state.captions.assistLive, true, "the answer");
    } finally {
        Object.assign(call, prior);
        reset();
    }
});

test("the Assist presenter: a browser stage is a share, its notice and Open in my view, and its call tab captures with no camera and keeps the capture off the stage", async () => {
    const prior = {send: call.send, vm: call.vm, guest: call.guest, join: call.join, pc: call.pc, presenterTab: call.presenterTab,
        capture: navigator.mediaDevices.getDisplayMedia, camera: navigator.mediaDevices.getUserMedia};
    const sent = [], navigations = [];
    let options = null, joined = null, cameraAsked = false, stopped = 0;
    const live = stream("video");
    live.getTracks().forEach(track => { track.stop = () => { stopped++; }; track.getSettings = () => ({width: 1440, height: 900}); });
    const stage = (kind, leg, revision) => call.handleFrame({rtc: "stage", callSessionId: "PR", revision, shareModeEnumId: "CsmAnyone",
        stage: {kind, callLegId: leg, requests: []}});
    try {
        reset();
        Object.assign(state, {current: "PR", legId: "ME", stageRevision: -1, stage: {kind: null, callLegId: null, requests: []}});
        call.pc = {}; call.chain = Promise.resolve(); call.guest = null;
        call.send = frame => sent.push(frame);
        call.vm = {setUrl(url) { navigations.push(url); }, activeContainers: {}};
        // the notice, and its end
        call.handleFrame({rtc: "presenter", callSessionId: "PR", presenterSessionId: "P1", state: "live", agentName: "Assist",
            account: "Sales viewer", externalWeb: false, guestsView: false, directors: ["ann"]});
        assert.equal(state.presenter.account, "Sales viewer");
        assert.ok(call.shareKind("browser") && call.shareKind("screen") && !call.shareKind("follow"));
        // a member page: the presenter's internal screen is offered as Open in my view, never followed
        stage("browser", "BROWSER", 1);
        await call.followFrame({rtc: "follow", action: "navigate", from: "OTHER", path: "/qapps/BasicComms/Home", params: {}});
        assert.equal(state.presenterPage, null, "only the presenter's leg");
        await call.followFrame({rtc: "follow", action: "navigate", from: "BROWSER", path: "/qapps/BasicComms/Chat",
            params: {chatRoomId: "R1", sessionToken: "x"}});
        assert.deepEqual(state.presenterPage, {path: "/qapps/BasicComms/Chat", params: {chatRoomId: "R1"}});
        assert.equal(state.following, false);
        call.openPresenterPage();
        assert.deepEqual(navigations, ["/qapps/BasicComms/Chat?chatRoomId=R1"]);
        assert.equal(call.presenterFollow("/qapps/BasicComms/Home", {}), false, "not this leg's stage: nothing sent");
        call.handleFrame({rtc: "presenter", callSessionId: "PR", presenterSessionId: "P1", state: "ended"});
        assert.equal(state.presenter, null);
        assert.equal(state.presenterPage, null);
        // the call tab: the content tab picked with no picker and no camera, joined publish-only
        navigator.mediaDevices.getDisplayMedia = async opts => { options = opts; return live; };
        navigator.mediaDevices.getUserMedia = async () => { cameraAsked = true; return stream("audio"); };
        call.join = async (id, leg, opts) => { joined = {id, leg, opts}; };
        const size = await call.presenterCapture("PR", "ME", false);
        assert.deepEqual(size, {width: 1440, height: 900});
        assert.equal(options.preferCurrentTab, false);
        assert.equal(options.selfBrowserSurface, "exclude");
        assert.equal(options.audio, false);
        assert.deepEqual(joined, {id: "PR", leg: "ME", opts: {publishOnly: true}});
        assert.equal(cameraAsked, false);
        assert.equal(call.presenterTab, true);
        // on its own browser stage it sends the content tab's screen; off the stage (a host's Stop) the capture stays
        stage("browser", "ME", 2);
        assert.equal(call.presenterFollow("/qapps/BasicComms/Home", {chatRoomId: "R1"}), true);
        assert.deepEqual(sent.filter(f => f.rtc === "follow").map(f => [f.action, f.path, f.params.chatRoomId]), [["navigate", "/qapps/BasicComms/Home", "R1"]]);
        assert.ok(call.presenterStatus().onStage);
        stage(null, null, 3);
        await new Promise(resolve => setTimeout(resolve, 0));
        assert.equal(stopped, 0, "the capture outlives a Stop presentation");
        assert.equal(state.sharing, true);
    } finally {
        Object.assign(call, {send: prior.send, vm: prior.vm, guest: prior.guest, join: prior.join, pc: prior.pc, presenterTab: prior.presenterTab});
        navigator.mediaDevices.getDisplayMedia = prior.capture;
        navigator.mediaDevices.getUserMedia = prior.camera;
        call.screenStream = null;
        Object.assign(state, {presenter: null, presenterPage: null, sharing: false, capture: null, stage: {kind: null, callLegId: null, requests: []}, stageRevision: -1});
        reset();
    }
});

test("a guest asks for their recording notice once a recording, not again at each frame: what they are answered has no id", async () => {
    const call = moqui.call;
    const saved = { guest: call.guest, recordingOf: call.state.recordingOf };
    const asked = [];
    const answers = { state: "recording", pauseReason: null, ackRequired: true, kind: "mixed", period: 0 };
    call.state.recordingOf = {};
    call.guest = { recording: async (name) => { asked.push(name); return { enabled: true, ackRequired: true, recording: answers, myConsent: { noticed: true } }; } };
    try {
        for (const [callRecordingId, state] of [["R1", "recording"], ["R1", "paused"], ["R1", "recording"], ["R2", "recording"], ["R2", "recording"]]) {
            call.recordingFrame({ callSessionId: "C1", callRecordingId, state });
            await new Promise((done) => setTimeout(done));
        }
        assert.deepEqual(asked, ["recordingState", "recordingState"]);
        assert.equal(call.state.recordingOf.C1.recording.state, "recording");
    } finally { call.guest = saved.guest; call.state.recordingOf = saved.recordingOf; }
});

// Seen on the phone: Allow pressed after the caller gave up left the camera and the microphone on for a call that was over
test("a camera or microphone that opens once its call is over goes off", async () => {
    reset();
    const media = navigator.mediaDevices, prior = { ask: media.getUserMedia, share: media.getDisplayMedia, pc: call.pc, cameraTx: call.cameraTx,
        prepareKeys: call.prepareKeys, connect: call.connect };
    let allow = [];
    const opened = [];
    const device = (...kinds) => {
        const one = stream(...kinds);
        one.stopped = 0;
        one.getTracks().forEach((track) => (track.stop = () => { one.stopped += 1; track.readyState = "ended"; }));
        opened.push(one);
        return one;
    };
    // the browser's question: it opens the devices when it is allowed
    media.getUserMedia = (wanted) => new Promise((resolve) => allow.push(() => resolve(device(...["audio", "video"].filter((kind) => wanted[kind])))));
    media.getDisplayMedia = () => new Promise((resolve) => allow.push(() => resolve(device("video"))));
    const settle = () => new Promise((resolve) => setTimeout(resolve, 10));
    const press = async () => { allow.splice(0).forEach((open) => open()); await settle(); };
    const off = (what) => {
        assert.ok(opened.length, what + ": opened");
        opened.splice(0).forEach((one) => assert.equal(one.stopped, one.getTracks().length, what));
        assert.equal(state.localStream, null, what);
    };
    const live = () => Object.assign(state, { current: "C1", legId: "L1", phase: "connected", localStream: null, calls: { C1: view("C1") } });
    call.prepareKeys = () => Promise.resolve(null);
    call.connect = () => Promise.resolve(null);
    try {
        // the answer: the call ends under the question
        call.join("C1", "L1", { video: true });
        await settle();
        call.hangUp("ended");
        await press();
        off("answered");
        // ended before the browser was asked: it is not asked, and the preview the join brought goes off
        let keys = null;
        call.prepareKeys = () => new Promise((resolve) => (keys = resolve));
        call.join("C1", "L1", { video: true, stream: device("audio", "video") });
        call.hangUp("ended");
        keys(null);
        await settle();
        assert.equal(allow.length, 0, "not asked");
        off("the preview");
        // left and joined again under the question: one stream is the call's, the other goes off
        call.prepareKeys = () => Promise.resolve(null);
        call.join("C1", "L1", { video: true });
        await settle();
        call.hangUp("left");
        call.join("C1", "L1", { video: true });
        await settle();
        await press();
        assert.deepEqual(opened.map((one) => one.stopped), [2, 0], "the first is off, the call's is on");
        call.hangUp("left");
        off("left");

        // the camera turned on later
        live();
        call.pc = { close() {} };
        call.addVideo();
        call.hangUp("ended");
        await press();
        off("the camera turned on");

        // pressed twice before the browser lets it: asked once; and one that comes beside a camera that is there goes off
        live();
        call.pc = { close() {} };
        const sent = { setTracks: call.setTracks, renegotiate: call.renegotiate, addTransceiver: null };
        call.pc.addTransceiver = () => ({ sender: {} });
        call.setTracks = (tracks) => (state.localStream = Object.assign(stream(), { getTracks: () => tracks, getVideoTracks: () => tracks, getAudioTracks: () => [] }));
        call.renegotiate = () => Promise.resolve(true);
        call.pendingOffer = false;
        try {
            const first = call.addVideo(), second = call.addVideo();
            assert.equal(allow.length, 1, "one camera asked for");
            await press();
            assert.deepEqual([await first, await second], [true, true]);
            state.localStream = null;
            const late = call.addVideo();
            state.localStream = device("video");
            await press();
            assert.equal(await late, false);
            assert.deepEqual(opened.splice(0).map((one) => one.stopped), [0, 0, 1], "the one that came late is off");
        } finally {
            Object.assign(call, { setTracks: sent.setTracks, renegotiate: sent.renegotiate });
            call.hangUp("ended");
        }

        // the other camera, asked for and being put in as the call ends
        const flip = async (end) => {
            live();
            const old = device("audio", "video");
            let put = null;
            state.localStream = old;
            call.cameraTx = { sender: { replaceTrack: () => new Promise((resolve) => (put = resolve)) } };
            const flipped = call.flipCamera();
            if (end === "asked") call.hangUp("ended");
            await press();
            if (end === "putting") { call.hangUp("ended"); put(); }
            assert.equal(await flipped, false);
            off("the other camera, " + end);
        };
        await flip("asked");
        await flip("putting");

        // the screen's share
        live();
        call.pc = { close() {} };
        state.stage = { kind: "screen", callLegId: "L1", requests: [] };
        const shared = call.shareScreen("window");
        await settle();
        call.hangUp("ended");
        await press();
        assert.equal(await shared, false);
        off("the screen");

        // the lobby's preview: its screen left, its call over, and a guest's page
        const screen = moqui.qvtComponents["m-call"].methods;
        const lobby = (known) => ({ video: true, call: state, preview: null, inThis: false, known, listDevices() {}, startMeter() {} });
        let page = lobby(view("C1"));
        screen.startPreview.call(page);
        screen.startPreview.call(page);
        assert.equal(allow.length, 1, "asked once");
        screen.stopPreview.call(page);
        await press();
        off("the screen left");
        page = lobby(view("C1"));
        screen.startPreview.call(page);
        page.known = view("C1", { status: "ended" });
        await press();
        off("the lobby's call over");
        page = lobby(view("C1"));
        screen.startPreview.call(page);
        await press();
        assert.equal(page.preview && page.preview.stopped, 0, "a preview still wanted stays on");
        screen.stopPreview.call(page);
        off("the preview stopped");
        page = Object.assign(lobby(view("C1")), { stopPreview: screen.stopPreview });
        screen.startPreview.call(page);
        await press();
        const over = moqui.qvtComponents["m-call"].watch["known.status"];
        over.call(page, "active");
        assert.equal(page.preview && page.preview.stopped, 0, "a call that goes on keeps its preview");
        over.call(page, "ended");
        off("the lobby's call over with the preview on");
        const guest = moqui.qvtComponents["m-call-guest"];
        page = { video: true, phase: "lobby", preview: null };
        guest.methods.startPreview.call(page);
        guest.beforeUnmount.call(page);
        await press();
        off("the guest's page left");
        assert.equal(page.preview, null);
    } finally {
        media.getUserMedia = prior.ask;
        media.getDisplayMedia = prior.share;
        Object.assign(call, { pc: prior.pc, cameraTx: prior.cameraTx, prepareKeys: prior.prepareKeys, connect: prior.connect, screenStream: null });
        reset();
        state.stage = { kind: null, callLegId: null, requests: [] };
    }
});

// The hooks a page takes part in a call by in its own way (docs/ui/Qvt-Client.md, "Calls on a page of your own").
// A media server's stand-in: the other end of this page's connection, which answers its join and its offers.
const mediaServer = () => {
    const other = new RTCPeerConnection();
    const server = { frames: [], heard: [], close: () => other.close() };
    const answer = async (frame, rtc) => {
        await other.setRemoteDescription({ type: "offer", sdp: frame.sdp });
        await other.setLocalDescription(await other.createAnswer());
        call.onFrame({ rtc, callSessionId: frame.callSessionId, callLegId: frame.callLegId, id: frame.id, generation: 1, sdp: other.localDescription.sdp });
    };
    other.ontrack = (event) => server.heard.push(event.track.kind);
    server.take = (frame) => {
        server.frames.push(frame);
        if (frame.rtc === "join") answer(frame, "joined");
        if (frame.rtc === "offer") answer(frame, "answer");
    };
    server.of = (rtc) => server.frames.filter((frame) => frame.rtc === rtc);
    return server;
};
const until = async (what, ready) => {
    for (let i = 0; i < 300; i++) {
        if (ready()) return;
        await new Promise((resolve) => setTimeout(resolve, 10));
    }
    throw new Error("waited for " + what);
};

test("a call joined to listen through a screen's own transitions asks for no device and misses none, and for the microphone when it is turned on", async () => {
    reset();
    const media = navigator.mediaDevices, prior = { ask: media.getUserMedia, request: moqui.request, send: call.send, notify: moqui.notifyMessages };
    const server = mediaServer(), urls = [], asked = [];
    const sound = new AudioContext();
    let allowed = false;
    media.getUserMedia = async (wanted) => {
        asked.push(JSON.stringify(wanted));
        if (!allowed) throw new DOMException("no", "NotAllowedError");
        return sound.createMediaStreamDestination().stream;
    };
    const known = view("Q1", { kind: "group" });
    moqui.request = async (url) => { urls.push(url); return { json: url.endsWith("/callState") ? { call: known } : {} }; };
    call.send = server.take;
    try {
        await call.join("Q1", "L1", { through: "/apps/hall/R1/", listenOnly: true });
        await until("the join's answer", () => server.of("mute").length);
        assert.deepEqual(asked, [], "no device is asked for");
        assert.equal(state.error, "", "and none is missed");
        assert.equal(state.muted, true);
        assert.deepEqual(server.of("mute").map((f) => f.audioMuted), [true], "the others are told that the microphone is off");
        assert.deepEqual(urls, ["/apps/hall/R1/callState", "/apps/hall/R1/iceServers"]);

        // what is no press on the page opens no microphone: the phone's own mute state, the talk key, here and the app's
        call.setHostMute(false);
        state.settings.pushToTalk = true;
        const space = new KeyboardEvent("keydown", { key: " ", bubbles: true, cancelable: true });
        document.body.dispatchEvent(space);
        assert.equal(space.defaultPrevented, false, "Space is the page's while there is no microphone");
        call.hostAction("talk-down");
        state.settings.pushToTalk = false;
        assert.deepEqual(asked, []);
        // refused by the user: said, and the call goes on as it was
        assert.equal(await call.addAudio(), false);
        assert.ok(state.error);
        assert.equal(state.listenOnly, true);
        // the call's own microphone button; pressed twice it asks once
        allowed = true;
        asked.length = 0;
        call.toggleMute();
        assert.equal(await call.addAudio(), true);
        await until("the microphone at the media server", () => server.heard.length);
        assert.deepEqual(asked, ['{"audio":true}'], "the microphone alone, once");
        assert.deepEqual([state.muted, state.listenOnly, state.error], [false, false, ""]);
        assert.equal(server.of("publish").pop().source, "microphone");
        assert.equal(server.of("mute").pop().audioMuted, false);
        call.toggleMute();
        assert.equal(state.muted, true, "from here it is muted as any");

        // the leave goes the same way, and once it ended nothing does
        await call.leave();
        assert.equal(urls.pop(), "/apps/hall/R1/leaveCall");
        await call.request("callState", { callSessionId: "Q2" }, "GET");
        assert.equal(urls.pop(), call.base() + "/callState", "another call goes as ever");
        call.remember(view("Q1", { status: "ended" }));
        await call.request("callState", { callSessionId: "Q1" }, "GET");
        assert.equal(urls.pop(), call.base() + "/callState");
        // a join to listen that is put on hold comes back so
        Object.assign(state, { current: "Q3", legId: "L1", listenOnly: true, calls: { Q3: view("Q3") } });
        assert.equal((await call.hold()).listenOnly, true);
    } finally {
        call.hangUp("ended");
        server.close();
        sound.close();
        media.getUserMedia = prior.ask;
        Object.assign(moqui, { request: prior.request, notifyMessages: prior.notify });
        call.send = prior.send;
        call.paths = {};
        reset();
    }
});

// One who joins to listen has no device opened wherever the call starts, and wherever it is taken: in the browser, in the
// desktop client's main window for its app window, or, through a screen's own transitions, in that app window itself.
test("started, joined or moved here to listen, a call asks for no device: on the page, in the app window that shows it, and in the main window's lobby", async () => {
    reset();
    const media = navigator.mediaDevices, host = window.moquiDesktop;
    const prior = { ask: media.getUserMedia, request: moqui.request, connect: call.connect, prepareKeys: call.prepareKeys, vm: call.vm };
    const asked = [], urls = [], opened = [], said = [];
    media.getUserMedia = async (wanted) => { asked.push(JSON.stringify(wanted)); return stream(...["audio", "video"].filter((kind) => wanted[kind])); };
    moqui.request = async (url, options) => { urls.push(url); said.push(options.params.tab); return { json: { callSessionId: "S1", callLegId: "L1" } }; };
    Object.assign(call, { connect: () => Promise.resolve(null), prepareKeys: () => Promise.resolve(null),
        vm: { currentPathList: ["qapps", "hall"], currentParameters: {}, setUrl: (url) => opened.push(url) } });
    const ways = { startCall: (options) => call.startCall({ chatRoomId: "R1" }, options), joinCall: (options) => call.joinCall("S1", options),
        moveHere: (options) => call.moveHere("S1", options) };
    const listening = () => [state.current, state.listenOnly, state.muted];
    try {
        for (const [name, start] of Object.entries(ways)) {
            await start({ listenOnly: true });
            assert.deepEqual([...listening(), asked], ["S1", true, true, []], name);
            call.hangUp("ended");
            await start({ listenOnly: true, through: "/apps/hall/R1" });
            assert.deepEqual([...listening(), asked], ["S1", true, true, []], name + " through");
            assert.equal(urls.pop(), "/apps/hall/R1/" + { startCall: "startCall", joinCall: "joinCall", moveHere: "moveCall" }[name]);
            assert.equal(state.panel, null, "the page that asks shows it");
            call.hangUp("ended");
            call.keepPath("S1", null);
        }
        // the desktop client's app window
        const shell = [];
        window.moquiDesktop = { openInShell: (path) => { shell.push(path); return Promise.resolve(); } };
        const preview = stream("video");
        let off = 0;
        preview.getTracks()[0].stop = () => (off += 1);
        for (const [name, start] of Object.entries(ways)) {
            said.length = 0;
            await start({ listenOnly: true, through: "/apps/hall/R1" });
            assert.deepEqual([...listening(), shell], ["S1", true, true, []], name + " in an app window");
            assert.equal(said[0], moqui.tab.id, "its own media: its own tab");
            call.hangUp("ended");
            call.keepPath("S1", null);
            said.length = 0;
            await start({ listenOnly: true, stream: preview });
            assert.deepEqual([state.current, shell.splice(0)], [null, [call.callUrl("S1") + "&listenOnly=true"]], name + " to the main window");
            // the main window is another tab, which joins with the leg that is made: a leg of this one's would be left beside it
            assert.ok(said.every((tab) => tab === undefined), name + " says no tab for it");
        }
        assert.equal(off, 3, "a preview's camera goes off where the call is taken elsewhere");
        window.moquiDesktop = host;
        assert.deepEqual(asked, []);

        // the lobby that address opens
        const screen = moqui.qvtComponents["m-call"], query = { callSessionId: "S1", listenOnly: "true" };
        const lobby = Object.assign(screen.data.call({ callSessionId: "S1", $root: { currentParameters: query } }), { callSessionId: "S1", $root: { currentParameters: query },
            inThis: false, known: view("S1", { myLegStatus: "none", myLegId: null }), listDevices() {}, startMeter() {}, load() {} });
        ["startPreview", "stopPreview", "pick", "join", "joinOptions"].forEach((name) => { lobby[name] = screen.methods[name].bind(lobby); });
        lobby.listenOnly = screen.computed.listenOnly.call(lobby);
        assert.equal(screen.computed.listenOnly.call({ callSessionId: "S2", $root: { currentParameters: query } }), false, "another call on the same screen");
        lobby.startPreview();
        assert.deepEqual([lobby.listenOnly, lobby.video, asked], [true, false, []]);
        lobby.join();
        await until("the call", () => state.current === "S1" && state.muted);
        assert.deepEqual([...listening(), asked], ["S1", true, true, []]);
        call.hangUp("ended");
        // its camera turned on: that alone
        lobby.startPreview();
        lobby.video = true;
        lobby.pick({});
        await until("the preview", () => lobby.preview && lobby.preview.getTracks().length);
        lobby.join();
        await until("the call with its camera", () => state.current === "S1" && state.localStream);
        assert.deepEqual([...listening(), asked, call.hasVideo()], ["S1", true, true, ['{"video":{"width":1280,"height":720}}'], true]);
    } finally {
        call.hangUp("ended");
        window.moquiDesktop = host;
        media.getUserMedia = prior.ask;
        moqui.request = prior.request;
        Object.assign(call, { connect: prior.connect, prepareKeys: prior.prepareKeys, vm: prior.vm, paths: {} });
        reset();
    }
});

test("a call taken off hold has its microphone as it was, and opens no page of another app; after a reload it is left the way it was joined", async () => {
    reset();
    const media = navigator.mediaDevices, prior = { ask: media.getUserMedia, request: moqui.request, connect: call.connect, prepareKeys: call.prepareKeys, vm: call.vm };
    const urls = [], opened = [], known = view("H1");
    let asked = 0;
    media.getUserMedia = async () => { asked += 1; return stream("audio"); };
    moqui.request = async (url) => { urls.push(url); return { json: url.endsWith("/callState") ? { call: known } : {} }; };
    Object.assign(call, { connect: () => Promise.resolve(null), prepareKeys: () => Promise.resolve(null),
        vm: { currentPathList: ["qapps", "hall"], currentParameters: {}, setUrl: (url) => opened.push(url) } });
    const mic = () => state.localStream.getAudioTracks()[0].enabled;
    try {
        for (const muted of [true, false]) {
            await call.join("H1", "L1", { through: "/apps/hall/R1", video: false });
            if (muted) call.toggleMute();
            assert.equal(mic(), !muted);
            await call.hold();
            // Telecom's own resume, as another phone call ends
            await call.hostHold("H1", false);
            assert.deepEqual([state.current, state.muted, mic()], ["H1", muted, !muted]);
            call.hangUp("left");
        }
        assert.equal(asked, 4);
        assert.deepEqual([opened, state.panel], [[], null], "the page that has it shows it");
        // another page of the tab: what it knows of the call's transitions is what the tab kept
        call.paths = {};
        call.paths = call.keptPaths();
        moqui.qvtComponents["m-call-dock"].methods.leaveElsewhere(known);
        assert.equal(urls.pop(), "/apps/hall/R1/leaveCall");
        call.remember(view("H1", { status: "ended" }));
        assert.deepEqual(call.keptPaths(), {});
        sessionStorage.setItem(moqui.scopedKey("moqui.call.paths"), '{"H2":["//evil.example"]}');
        assert.deepEqual(call.keptPaths(), {}, "a path of this server only");
    } finally {
        sessionStorage.removeItem(moqui.scopedKey("moqui.call.paths"));
        call.hangUp("ended");
        media.getUserMedia = prior.ask;
        moqui.request = prior.request;
        Object.assign(call, { connect: prior.connect, prepareKeys: prior.prepareKeys, vm: prior.vm, paths: {} });
        reset();
    }
});

// The requests carry the session's token
test("a call goes through no address of another server", async () => {
    reset();
    const request = moqui.request, urls = [];
    moqui.request = async (url) => { urls.push(url); return { json: {} }; };
    try {
        for (const through of ["https://evil.example/apps", "//evil.example/apps", "/\\evil.example", "javascript:alert(1)", "apps/hall", "/apps/hall?x=1"]) {
            assert.throws(() => call.join("Q1", "L1", { through, listenOnly: true }), /not a path of this server/);
            assert.throws(() => call.watchRooms(["R1"], { through }), /not a path of this server/);
        }
        assert.equal(state.current, null);
        assert.deepEqual(urls, []);
    } finally {
        moqui.request = request;
        reset();
    }
});

test("each person is heard as loud as the page says, on their next device too, for the call's length; an iPhone by a gain", () => {
    reset();
    const Ctx = window.AudioContext, made = [];
    window.AudioContext = function () {
        const node = (more) => Object.assign({ connect: (to) => to, disconnect() { this.gone = true; } }, more);
        Object.assign(this, { state: "suspended", currentTime: 0, listeners: [], close() {}, resume: () => Promise.resolve(),
            createMediaStreamSource: () => node({}), addEventListener(type, fn) { this.listeners.push(fn); },
            createGain: () => { this.gain = node({ gain: { value: 1, setTargetAtTime(value) { this.value = value; } } }); return this.gain; } });
        made.push(this);
    };
    const audio = moqui.qvtComponents["m-call-audio"];
    const heard = (stream) => audio.computed.volume.call({ stream });
    try {
        Object.assign(state, { current: "V1", legId: "L1", phase: "connected", calls: { V1: view("V1") } });
        call.remote("L2").stream = stream("audio");
        call.remote("L2").screen = stream("video", "audio");
        assert.equal(heard(state.remotes.L2.stream), 1, "in full until the page says otherwise");
        call.setVolume("L2", 0.4);
        assert.deepEqual([heard(state.remotes.L2.stream), heard(state.remotes.L2.screen)], [0.4, 0.4], "their voice and what they share");
        // Bob moves the call to his phone: the same person
        state.calls.V1.participants[1].legs.push({ callLegId: "L9", status: "answered", movedFromLegId: "L2" });
        call.remote("L9").stream = stream("audio");
        assert.equal(heard(state.remotes.L9.stream), 0.4);
        call.setVolume("L9", 7);
        assert.deepEqual([call.volumeOf("L2"), call.volumeOf("L9")], [1, 1]);
        call.setVolume("L9", "loud");
        assert.equal(call.volumeOf("L9"), 1, "no number, no change");

        const el = document.createElement("audio"), voice = state.remotes.L2.stream;
        call.volumeTaken = null;
        call.hear(el, voice, 0.4);
        assert.equal(Math.round(el.volume * 100), 40);
        assert.equal(made.length, 0, "no audio graph where the element takes its volume");
        call.volumeTaken = false;
        call.hear(el, voice, 0.4);
        assert.equal(made[0].gain.gain.value, 0.4);
        assert.equal(el.muted, false, "heard as it is until the page may sound by itself");
        made[0].state = "running";
        made[0].listeners.forEach((fn) => fn());
        assert.equal(el.muted, true, "then through the gain alone");
        call.hear(el, voice, 0.7);
        assert.equal(made[0].gain.gain.value, 0.7);
        call.hear(el, voice, 0);
        assert.deepEqual([el.muted, made[0].gain.gone], [true, true]);
        call.hear(el, voice, 1);
        assert.equal(el.muted, false);

        // another call answered with this one on hold, and this one again: as it was, until it ended
        call.setVolume("L2", 0);
        call.hangUp("held");
        Object.assign(state, { current: "V2", legId: "L1" });
        assert.equal(call.volumeOf("L2"), 1, "the other call's people are heard in full");
        call.setVolume("L3", 0.5);
        call.hangUp("left");
        state.current = "V1";
        assert.deepEqual([call.volumeOf("L2"), call.volumeOf("L3")], [0, 1]);
        call.hangUp("ended");
        call.remember(view("V2", { status: "ended" }));
        assert.deepEqual(Object.keys(state.volumes), [], "and gone with the call");
    } finally {
        window.AudioContext = Ctx;
        call.volumeTaken = null;
        reset();
    }
});

test("what is received of each person is the most that any part of the page wishes for; without a wish it is as ever", async () => {
    reset();
    const send = call.send, wait = call.LOWER_WAIT_MS;
    let sent = {};
    call.send = (frame) => { if (frame.rtc === "subscribe") sent[frame.publisher] = frame.layer; };
    const took = () => { const out = sent; sent = {}; return out; };
    call.LOWER_WAIT_MS = 30;
    const wall = call.wish("wall"), seats = call.wish("seats");
    try {
        Object.assign(state, { current: "W1", legId: "L1", phase: "connected", speaker: "L2", calls: { W1: view("W1") } });
        ["L2", "L3", "L4"].forEach((leg) => call.remote(leg));
        Object.assign(call, { sentLayers: {}, offScreen: true, windowAway: false });
        call.chooseLayers();
        assert.deepEqual(took(), { L2: "mid", L3: "none", L4: "none" }, "the call's own window alone");
        seats.set({ L2: { camera: "low" }, L3: { camera: "low" } });
        assert.deepEqual(took(), { L3: "low" }, "the window's larger picture of L2 stays");
        wall.set({ L3: { camera: "medium" }, L4: { screen: true } });
        assert.deepEqual(took(), { L3: "mid", L4: "high" });
        // less is asked for once it stays less
        wall.set({});
        assert.deepEqual(took(), {});
        wall.set({ L4: { screen: true } });
        await until("less", () => sent.L3);
        assert.deepEqual(took(), { L3: "low" });
        // the call's window put away shows nobody
        call.setWindowAway(true);
        await until("the window's picture gone", () => sent.L2);
        assert.deepEqual(took(), { L2: "low" });
        // a share that is shown has a poor network to itself, whoever wishes for a camera; one nobody looks at has not
        Object.assign(state, { stage: { kind: "screen", callLegId: "L4", requests: [] }, network: { level: "poor" } });
        call.chooseLayers();
        await until("the cameras gone", () => sent.L2 && sent.L3);
        assert.deepEqual(took(), { L2: "none", L3: "none" });
        wall.set({ L4: { camera: "low" } });
        await until("the share no more", () => sent.L4);
        assert.deepEqual(took(), { L2: "low", L3: "low", L4: "low" });
        wall.set({ L4: { screen: true } });
        Object.assign(state, { stage: { kind: null, callLegId: null, requests: [] }, network: null });
        call.chooseLayers();
        assert.deepEqual(took(), { L4: "high" });
        wall.end();
        wall.set({ L2: { camera: "high" } });
        await until("the wall gone", () => sent.L4);
        assert.deepEqual(took(), { L4: "none" }, "an ended wish asks for nothing more");
        seats.end();
        assert.deepEqual(took(), { L2: "mid", L3: "none" }, "as ever");
    } finally {
        wall.end();
        seats.end();
        call.hangUp("left");
        Object.assign(call, { send, LOWER_WAIT_MS: wait, offScreen: false, windowAway: false });
        reset();
    }
});

test("the calls of watched rooms: asked for once, kept by the pushes, and gone for a room the user is taken out of", async () => {
    reset();
    const request = moqui.request, asked = [];
    let answer = [], hold = null;
    moqui.request = async (url, options) => {
        asked.push(url + " " + options.params.chatRoomIdList);
        const json = { roomCallList: answer };
        if (hold) await hold;
        return { json };
    };
    const push = (message) => call.receive({ message: JSON.stringify(message) });
    const settle = () => new Promise((resolve) => setTimeout(resolve, 5));
    try {
        answer = [{ chatRoomId: "R1", callSessionId: "C1", inCount: 2 }, { chatRoomId: "R2", callSessionId: null, inCount: 0 }];
        const end = call.watchRooms(["R1", "R2"], { through: "/apps/hall" }), endToo = call.watchRooms(["R1", "R3"], { through: "/apps/hall" });
        await settle();
        assert.deepEqual(asked, ["/apps/hall/roomCalls R1,R2,R3"], "one request, each room once");
        assert.deepEqual(state.roomCalls, { R1: { callSessionId: "C1", inCount: 2 }, R2: { callSessionId: null, inCount: 0 } }, "R3 is not told of");
        push({ type: "roomCall", chatRoomId: "R1", callSessionId: "C1", inCount: 3 });
        push({ type: "roomCall", chatRoomId: "R7", callSessionId: "C7", inCount: 1 });
        assert.deepEqual([state.roomCalls.R1.inCount, state.roomCalls.R7], [3, undefined]);
        // an answer that was on its way as a push came is older than the push
        let go;
        hold = new Promise((resolve) => (go = resolve));
        push({ kind: "room", action: "changed", chatRoomId: "R1" });
        await settle();
        push({ type: "roomCall", chatRoomId: "R1", callSessionId: null, inCount: 0 });
        go();
        await settle();
        assert.deepEqual(state.roomCalls.R1, { callSessionId: null, inCount: 0 });
        // taken out of the room: gone at once, and asked again
        hold = null;
        answer = [];
        push({ kind: "room", action: "left", chatRoomId: "R2" });
        assert.equal(state.roomCalls.R2, undefined);
        await settle();
        assert.equal(asked.pop(), "/apps/hall/roomCalls R2");
        end();
        end();
        assert.ok(state.roomCalls.R1, "another part of the page still watches it");
        endToo();
        push({ type: "roomCall", chatRoomId: "R1", callSessionId: "C2", inCount: 1 });
        assert.deepEqual(state.roomCalls, {});
        asked.length = 0;
        call.watchRooms(Array.from({ length: 150 }, (_, i) => "N" + i))();
        await settle();
        assert.deepEqual(asked, [], "ended before it was asked");
        const endMany = call.watchRooms(Array.from({ length: 150 }, (_, i) => "N" + i));
        await settle();
        assert.deepEqual(asked.map((one) => one.split(",").length), [100, 50]);
        endMany();
        // the same room through two screens' transitions: what one does not tell the other may, and is kept
        asked.length = 0;
        let answerOne = null;
        const oneAnswers = async () => { await settle(); answerOne(); await settle(); };
        moqui.request = async (url) => {
            asked.push(url);
            // the one that does not tell it answers last
            if (url.startsWith("/apps/one")) await new Promise((resolve) => (answerOne = resolve));
            return { json: { roomCallList: url.startsWith("/apps/two") ? [{ chatRoomId: "R9", callSessionId: "C9", inCount: 1 }] : [] } };
        };
        const one = call.watchRooms(["R9"], { through: "/apps/one" });
        await oneAnswers();
        assert.equal(state.roomCalls.R9, undefined);
        const two = call.watchRooms(["R9"], { through: "/apps/two" }), twice = call.watchRooms(["R9"], { through: "/apps/two" });
        await settle();
        assert.deepEqual(asked, ["/apps/one/roomCalls", "/apps/two/roomCalls"]);
        assert.equal(state.roomCalls.R9.inCount, 1);
        two();
        push({ kind: "room", action: "changed", chatRoomId: "R9" });
        await oneAnswers();
        assert.deepEqual(asked.slice(2), ["/apps/one/roomCalls", "/apps/two/roomCalls"], "each asked again");
        assert.equal(state.roomCalls.R9.inCount, 1);
        one();
        call.askRooms(["R9"]);
        await settle();
        assert.deepEqual(asked.slice(4), ["/apps/two/roomCalls"], "the path of the watch that is left");
        twice();
        assert.deepEqual(state.roomCalls, {});
    } finally {
        moqui.request = request;
        call.roomWatches.clear();
        state.roomCalls = {};
        reset();
    }
});

test("raised hands have the media server's order, this page's own too", () => {
    reset();
    const send = call.send, pc = call.pc;
    call.send = () => {};
    call.pc = {};
    const hand = (from, raised, handOrder) => call.handleFrame({ rtc: "hand", callSessionId: "H1", from, callLegId: from, raised, handOrder });
    try {
        Object.assign(state, { current: "H1", legId: "L1", hand: false });
        call.toggleHand();
        hand("L2", true, 1);
        hand(undefined, true, 2);
        assert.deepEqual([state.hand, state.handOrder, state.remotes.L2.handOrder], [true, 2, 1]);
        hand("L2", false);
        assert.deepEqual([state.handOrder, state.remotes.L2.hand, state.remotes.L2.handOrder], [2, false, 0]);
        call.toggleHand();
        hand(undefined, true, 2);
        assert.deepEqual([state.hand, state.handOrder], [false, 0], "a late answer to the press before");
        call.handleFrame({ rtc: "mute", callSessionId: "H1", from: "L1", audioMuted: true });
        assert.deepEqual(Object.keys(state.remotes), ["L2"], "this page is not one of the others");
    } finally {
        Object.assign(call, { send, pc });
        Object.assign(state, { hand: false, handOrder: 0 });
        reset();
    }
});
