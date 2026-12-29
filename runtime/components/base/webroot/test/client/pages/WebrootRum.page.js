/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
"use strict";
const otlp = moqui.rum.otlp;
test("spans and logs are OTLP/JSON with nanosecond text times and typed attributes", () => {
    assert.equal(otlp.nanos(1761800000123.5), "1761800000123500000");
    const span = otlp.span({ traceId: "a".repeat(32), spanId: "b".repeat(16), parentSpanId: "c".repeat(16), name: "GET", kind: "client",
        start: 1000, end: 1001.25, error: "status 500", attributes: { "url.path": "/apps/x", "http.response.status_code": 500, ratio: 0.5, skip: "", none: null } });
    assert.equal(span.kind, 3);
    assert.equal(span.startTimeUnixNano, "1000000000");
    assert.equal(span.endTimeUnixNano, "1001250000");
    assert.equal(span.parentSpanId, "c".repeat(16));
    assert.equal(span.status.code, 2);
    assert.deepEqual(span.attributes, [{ key: "url.path", value: { stringValue: "/apps/x" } },
        { key: "http.response.status_code", value: { intValue: "500" } }, { key: "ratio", value: { doubleValue: 0.5 } }]);
    const traces = otlp.traces([span], { "session.id": "s" });
    assert.equal(traces.resourceSpans[0].scopeSpans[0].spans[0], span);
    const log = otlp.log({ time: 2000, message: "boom", attributes: { "exception.type": "TypeError" } });
    assert.equal(log.severityNumber, 17);
    assert.equal(log.body.stringValue, "boom");
    assert.equal(otlp.logs([log], {}).resourceLogs[0].scopeLogs[0].logRecords.length, 1);
});
test("only the path of an address is kept, and sampling is decided from the id", () => {
    assert.equal(otlp.pathOf("/qapps/system?token=secret#x"), "/qapps/system");
    assert.equal(otlp.pathOf("https://elsewhere.test/a?b=1"), "https://elsewhere.test/a");
    assert.equal(otlp.sampled("00000000ffff", 0.01), true);
    assert.equal(otlp.sampled("ffffffff0000", 0.99), false);
    assert.equal(otlp.sampled("anything", 1), true);
    assert.equal(otlp.sampled("00000000", 0), false);
    assert.match(otlp.randomHex(32), /^[0-9a-f]{32}$/);
});
test("a replay masks every input and all text but what the unmask selector names", () => {
    const options = otlp.replayOptions({ replayUnmaskSelector: ".m-menu", replayBlockSelector: ".secret" }, () => {});
    assert.equal(options.maskAllInputs, true);
    assert.equal(options.maskTextSelector, "*");
    assert.equal(options.recordCanvas, false);
    assert.match(options.blockSelector, /\[data-moqui-block\]/);
    assert.match(options.blockSelector, /\.secret/);
    const menu = document.createElement("div"); menu.className = "m-menu"; const label = document.createElement("span"); menu.appendChild(label);
    const other = document.createElement("span");
    assert.equal(options.maskTextFn("Orders", label), "Orders");
    assert.equal(options.maskTextFn("Jane Doe 42", other), "**** *** **");
});
test("replay request limits admit a default full snapshot and preserve explicit caps", async () => {
    const sent=[],stops=[],pending=[];
    const options={replayId:'ui-review-replay-0001',now:()=>1000,url:()=>'/qapps/gallery',
        send:body=>{sent.push(body);return new Promise(resolve=>pending.push(resolve));},onStop:why=>stops.push(why)};
    const meta={type:4,timestamp:1000,data:{href:'/qapps/gallery',width:1920,height:1080}};
    const snapshot={type:2,timestamp:1001,data:{node:{type:0,childNodes:[{type:3,textContent:'*'.repeat(303008)}]}}};
    const capture=otlp.replayQueue(options);
    assert.equal(capture.add(meta),true);assert.equal(capture.add(snapshot),true);capture.flush();
    assert.equal(sent.length,1);assert.deepEqual(JSON.parse(sent[0]).events,[meta,snapshot]);
    assert.ok(new TextEncoder().encode(sent[0]).length>262144);
    assert.ok(new TextEncoder().encode(sent[0]).length<=1048576);
    assert.equal(JSON.parse(sent[0]).seq,0);assert.deepEqual(stops,[]);
    pending[0]({ok:true,status:200});await Promise.resolve();
    assert.equal(capture.status.inFlightBytes,0);
    const capped=otlp.replayQueue(Object.assign({},options,{bodyLimit:262144}));
    capped.add(meta);assert.equal(capped.add(snapshot),false);
    assert.equal(capped.status.queuedBytes,0,'an oversized first snapshot does not leave a standalone Meta chunk');
    assert.equal(stops[0],'one event exceeds the request size limit');assert.equal(sent.length,1);
    const zero=otlp.replayQueue(Object.assign({},options,{bodyLimit:0}));
    assert.equal(zero.add(meta),false,'an explicit zero is not replaced by the default');
});
test("replay chunks keep UTF-8 events ordered with bounded pending and in-flight data", async () => {
    const sent=[],pending=[],stops=[],bodyLimit=700;
    const capture=otlp.replayQueue({replayId:'ui-review-replay-0002',bodyLimit,maxBytes:10000,now:()=>1000,url:()=>'/qapps/gallery',
        send:body=>{sent.push(body);return new Promise(resolve=>pending.push(resolve));},onStop:why=>stops.push(why)});
    const events=Array.from({length:5},(_,index)=>({type:3,timestamp:1000+index,data:{index,text:'界'.repeat(60)}}));
    for(let index=0;index<4;index++)assert.equal(capture.add(events[index]),true);
    assert.equal(sent.length,1,'only one request is sent before its response');
    assert.ok(capture.status.inFlightBytes<=bodyLimit);
    assert.ok(capture.status.queuedBytes<bodyLimit);
    assert.equal(capture.add(events[4]),false);assert.deepEqual(stops,['pending replay buffer is full']);
    pending[0]({ok:true,status:200});await Promise.resolve();
    assert.equal(sent.length,2);assert.deepEqual(sent.map(body=>JSON.parse(body).seq),[0,1]);
    assert.deepEqual(sent.flatMap(body=>JSON.parse(body).events),events.slice(0,4));
    assert.ok(sent.every(body=>new TextEncoder().encode(body).length<=bodyLimit));
    pending[1]({ok:true,status:200});await Promise.resolve();assert.equal(capture.status.queuedBytes,0);
    // Old trace context must not make an event that fits a fresh chunk appear indivisibly oversized.
    let url='/qapps/old/'+ 'x'.repeat(1000);
    const edgeSent=[],edgePending=[],edgeStops=[];
    const edge=otlp.replayQueue({replayId:'ui-review-replay-0004',bodyLimit:8500,now:()=>1000,url:()=>url,
        send:body=>{edgeSent.push(body);return new Promise(resolve=>edgePending.push(resolve));},onStop:why=>edgeStops.push(why)});
    const earlier={type:3,timestamp:1000,data:{text:'masked'}};
    edge.add(earlier);for(let index=0;index<200;index++)edge.trace(index.toString(16).padStart(32,'0'));
    url='/qapps/new';const nearLimit={type:2,timestamp:1001,data:{text:'*'.repeat(8200)}};
    assert.equal(edge.add(nearLimit),true);assert.equal(edgeSent.length,1);
    assert.equal(JSON.parse(edgeSent[0]).traceIds.length,200);
    edgePending[0]({ok:true,status:200});await Promise.resolve();
    assert.equal(edgeSent.length,2);assert.deepEqual(edgeSent.flatMap(body=>JSON.parse(body).events),[earlier,nearLimit]);
    assert.deepEqual(edgeStops,[]);assert.ok(edgeSent.every(body=>new TextEncoder().encode(body).length<=8500));
    edgePending[1]({ok:true,status:200});await Promise.resolve();
});
test("replay reserves cumulative event bytes before responses and discards pending data on failure", async () => {
    const event={type:3,timestamp:1000,data:{text:'masked'}};
    const eventBytes=new TextEncoder().encode(JSON.stringify([event])).length;
    const sent=[],pending=[],stops=[];
    const options={replayId:'ui-review-replay-0003',maxBytes:eventBytes*2,now:()=>1000,url:()=>'/qapps/gallery',
        send:body=>{sent.push(body);return new Promise(resolve=>pending.push(resolve));},onStop:why=>stops.push(why)};
    const capture=otlp.replayQueue(options);
    capture.add(event);capture.flush();assert.equal(capture.status.reservedBytes,eventBytes);
    assert.equal(capture.add(event),true);assert.equal(capture.add(event),false);
    assert.equal(capture.status.reservedBytes+capture.status.queuedBytes,eventBytes*2);
    pending[0]({ok:true,status:200});await Promise.resolve();pending[1]({ok:true,status:200});await Promise.resolve();
    assert.equal(capture.status.reservedBytes,eventBytes*2);assert.equal(sent.length,2);
    assert.deepEqual(stops,['event size limit reached']);
    const failed=otlp.replayQueue(Object.assign({},options,{maxBytes:10000}));
    failed.add(event);failed.flush();failed.add(event);
    pending[2]({ok:false,status:413,text:'DO NOT LOG CAPTURED CONTENT'});await Promise.resolve();
    assert.equal(sent.length,3);assert.equal(failed.status.queuedBytes,0);assert.equal(failed.add(event),false);
    assert.equal(stops[1],'request rejected (HTTP 413)');
    assert.equal(stops.join(' ').includes('DO NOT LOG'),false);
});
test("with RUM on, a request carries a traceparent and its CLIENT span is posted with the session token", async () => {
    const config = document.createElement("script");
    config.type = "application/json"; config.id = "moqui-config";
    config.textContent = JSON.stringify({ rum: { sampleRatio: 1, errorSampleRatio: 1, replay: true, replaySampleRatio: 1 } });
    document.body.appendChild(config);
    const sent = [];
    moqui.request = (url, options) => Promise.resolve({ status: 200, url, options });
    window.fetch = (url, init) => { sent.push({ url, init }); return Promise.resolve({ ok: true }); };
    const previous={loadScript:moqui.loadScript,rrweb:window.rrweb};
    moqui.loadScript=()=>Promise.resolve();
    window.rrweb={record(options){
        options.emit({type:4,timestamp:1000,data:{href:'/qapps/gallery'}});
        options.emit({type:2,timestamp:1001,data:{node:{attributes:{_cssText:'界'.repeat(25000)}}}});
        return ()=>{};
    }};
    try {
        await new Promise((resolve, reject) => {
            const script = document.createElement("script");
            script.src = "/js/WebrootRum.js?rum-on"; script.onload = resolve; script.onerror = reject;
            document.head.appendChild(script);
        });
        const result = await moqui.request("/apps/system/Home?x=1", { method: "get" });
        assert.match(result.options.headers.traceparent, /^00-[0-9a-f]{32}-[0-9a-f]{16}-01$/);
        moqui.sessionToken = "token-1";
        moqui.rum.flush();
        const post = sent.find((item) => item.url === "/rum/traces");
        assert.ok(post, JSON.stringify(sent.map((item) => item.url)));
        assert.equal(post.init.headers["X-CSRF-Token"], "token-1");
        const body = JSON.parse(post.init.body);
        const span = body.resourceSpans[0].scopeSpans[0].spans.find((item) => item.name === "GET");
        assert.equal(span.kind, 3);
        assert.equal(span.traceId + "-" + span.spanId, result.options.headers.traceparent.slice(3, 52));
        assert.ok(span.attributes.some((item) => item.key === "url.path" && item.value.stringValue === "/apps/system/Home"));
        moqui.rum.error(new TypeError("rum fixture"), "test");
        moqui.rum.flush();
        const logs = sent.find((item) => item.url === "/rum/logs");
        assert.ok(logs);
        assert.equal(JSON.parse(logs.init.body).resourceLogs[0].scopeLogs[0].logRecords[0].body.stringValue, "rum fixture");
        const replay=sent.find(item=>item.url==='/rum/replay');
        assert.ok(replay);
        assert.ok(new TextEncoder().encode(replay.init.body).length>60000);
        assert.equal(replay.init.keepalive,false,'UTF-8 replay bytes determine the keepalive limit');
        assert.deepEqual(JSON.parse(replay.init.body).events.map(event=>event.type),[4,2]);
    } finally {moqui.loadScript=previous.loadScript;window.rrweb=previous.rrweb;}

});
test("a synchronous oversized initial snapshot disposes its recorder after startup returns", async () => {
    const config=document.getElementById('moqui-config');
    const previous={config:config.textContent,loadScript:moqui.loadScript,rrweb:window.rrweb,request:moqui.request,info:console.info};
    const notices=[];let disposed=0;
    config.textContent=JSON.stringify({rum:{sampleRatio:0,errorSampleRatio:0,replay:true,replaySampleRatio:1,replayBodyLimit:512}});
    moqui.loadScript=()=>Promise.resolve();console.info=message=>notices.push(message);
    window.rrweb={record(options){
        options.emit({type:4,timestamp:1000,data:{href:'/qapps/gallery'}});
        options.emit({type:2,timestamp:1001,data:{text:'*'.repeat(2000)}});
        return ()=>disposed++;
    }};
    const script=document.createElement('script');
    try {
        script.src='/js/WebrootRum.js?replay-startup';
        await new Promise((resolve,reject)=>{script.onload=resolve;script.onerror=reject;document.head.appendChild(script);});
        await Promise.resolve();await Promise.resolve();
        assert.equal(disposed,1);
        assert.equal(moqui.rum.replayStatus.state,'stopped');
        assert.equal(moqui.rum.replayStatus.reason,'one event exceeds the request size limit');
        assert.deepEqual(notices,['Session replay stopped: one event exceeds the request size limit']);
    } finally {
        script.remove();config.textContent=previous.config;moqui.loadScript=previous.loadScript;
        window.rrweb=previous.rrweb;moqui.request=previous.request;console.info=previous.info;
    }
});

// ---- client events (telemetry/client) ----

// A clock whose timers run only when the test moves it on.
const testClock = () => {
    let time = 1000, seq = 0;
    const timers = new Map();
    return {
        now: () => time,
        later: (fn, ms) => { seq++; timers.set(seq, { at: time + ms, fn }); return seq; },
        cancel: (id) => { timers.delete(id); },
        advance(ms) {
            const until = time + ms;
            for (let next = null; ; next = null) {
                for (const [id, timer] of timers) if (timer.at <= until && (!next || timer.at < next[1].at)) next = [id, timer];
                if (!next) break;
                timers.delete(next[0]);
                time = next[1].at;
                next[1].fn();
            }
            time = until;
        }
    };
};
const measured = (options) => {
    const clock = testClock(), events = [], attempts = [];
    const measure = otlp.measure(Object.assign({ now: clock.now, later: clock.later, cancel: clock.cancel, path: () => "/qapps/orders",
        emit: (name, attributes) => events.push({ name, attributes }), finish: (span) => attempts.push(span) }, options));
    return { clock, events, attempts, measure };
};
const fixture = () => {
    const box = document.createElement("div");
    box.innerHTML = '<form name="EditOrder"><input name="quantity" type="text"><textarea name="note"></textarea>' +
        '<select name="carrier"><option value="a">A</option></select><button name="save" type="button">Save</button></form>' +
        '<a href="/qapps/orders/createOrder?x=1" id="create">Create</a><span id="plain">text</span>';
    document.body.appendChild(box);
    return box;
};

test("with the client level off, the page starts nothing: no listener, timer, observer or request", async () => {
    let config = document.getElementById("moqui-config");
    if (!config) {
        config = document.createElement("script");
        config.type = "application/json"; config.id = "moqui-config";
        document.body.appendChild(config);
    }
    const before = config.textContent;
    const calls = [];
    const saved = { win: window.addEventListener, doc: document.addEventListener, interval: window.setInterval, fetch: window.fetch,
        observer: window.MutationObserver };
    const appliers = moqui.preferenceAppliers;
    moqui.preferenceAppliers = {};
    window.addEventListener = function (type) { calls.push("window " + type); return saved.win.apply(this, arguments); };
    document.addEventListener = function (type) { calls.push("document " + type); return saved.doc.apply(this, arguments); };
    window.setInterval = function () { calls.push("interval"); return saved.interval.apply(this, arguments); };
    const posts = [];
    let answer = {};
    window.fetch = function (url, init) {
        calls.push("fetch " + url); posts.push({ url, body: String(init.body) });
        return Promise.resolve({ ok: true, json: () => Promise.resolve(answer) });
    };
    window.MutationObserver = function () { calls.push("observer"); return new saved.observer(() => {}); };
    const load = (level, tag) => new Promise((resolve, reject) => {
        config.textContent = JSON.stringify({ clientTelemetry: { level }, userId: "ada" });
        const script = document.createElement("script");
        script.src = "/js/WebrootRum.js?" + tag; script.onload = () => { script.remove(); resolve(); }; script.onerror = reject;
        document.head.appendChild(script);
    });
    try {
        for (const level of ["off", "crash", "nonsense"]) {
            calls.length = 0;
            await load(level, "level-" + level);
            assert.deepEqual(calls, [], level);
            assert.equal(moqui.rum.event, undefined, level);
            assert.equal(moqui.rum.measure, undefined, level);
        }
        assert.equal(moqui.rum.level, "off");
        calls.length = 0;
        await load("interaction", "level-interaction");
        assert.equal(moqui.rum.level, "interaction");
        for (const call of ["document pointerdown", "document keydown", "observer", "window pagehide"]) assert.ok(calls.includes(call), call);
        assert.equal(calls.filter((call) => call.startsWith("fetch")).length, 0, "nothing is sent before a flush");

        // turned off on the preferences page: what waits is dropped, one request to delete the browser's records is sent,
        // with the token that was on them, and nothing after it
        const key = "moqui.deletion.id.ada";
        const settled = () => new Promise((resolve) => setTimeout(resolve, 0));
        const send = async (rum) => { rum.event("moqui.search", { "moqui.search.scope": "test" }); rum.flush(); await settled(); };
        let rum = moqui.rum;
        await send(rum);
        const token = localStorage.getItem(key);
        assert.match(token, /^[0-9a-f]{32}$/);
        assert.equal(posts.length, 1);
        assert.ok(posts[0].body.includes(token), "each batch has the token");
        rum.event("moqui.search", { "moqui.search.scope": "waiting" });
        moqui.preferenceAppliers["telemetry.client.level"]("off");
        assert.equal(posts.length, 2);
        assert.ok(posts[1].body.includes("moqui.telemetry.deletion_request") && posts[1].body.includes(token));
        assert.equal(localStorage.getItem(key), null, "the next token is a new one");
        await send(rum);
        assert.equal(posts.length, 2, "nothing more is sent");

        // turned off elsewhere: the server's answer, or another tab of this browser, stops the page with no request of its own
        await load("interaction", "level-answered");
        rum = moqui.rum;
        answer = { level: "off", tracing: false };
        await send(rum);
        assert.equal(posts.length, 3);
        assert.notEqual(localStorage.getItem(key), token);
        await send(rum);
        assert.equal(rum.level, "off");
        // by the user, in another browser: this one's records are asked to be deleted too
        const kept = localStorage.getItem(key);
        await load("interaction", "level-opted-out");
        answer = { level: "off", tracing: false, optedOut: true };
        await send(moqui.rum);
        assert.equal(posts.length, 5);
        assert.ok(posts[4].body.includes("moqui.telemetry.deletion_request") && posts[4].body.includes(kept));
        assert.equal(localStorage.getItem(key), null);
        answer = {};
        await load("interaction", "level-other-tab");
        rum = moqui.rum;
        window.dispatchEvent(new StorageEvent("storage", { key, newValue: null }));
        await send(rum);
        assert.equal(rum.level, "off");
        assert.equal(posts.length, 5);
    } finally {
        window.addEventListener = saved.win; document.addEventListener = saved.doc; window.setInterval = saved.interval;
        window.fetch = saved.fetch; window.MutationObserver = saved.observer; config.textContent = before;
        localStorage.removeItem("moqui.deletion.id.ada"); moqui.preferenceAppliers = appliers;
    }
});

test("inputs are counted without reading a value, a key or a text", () => {
    const reads = [];
    // each getter is trapped where it is defined (KeyboardEvent's which is UIEvent's)
    const trap = (proto, names) => names.map((name) => {
        let owner = proto;
        while (owner && !Object.getOwnPropertyDescriptor(owner, name)) owner = Object.getPrototypeOf(owner);
        assert.ok(owner, "no " + name + " to trap");
        const own = Object.getOwnPropertyDescriptor(owner, name);
        Object.defineProperty(owner, name, { configurable: true, get() { reads.push(name); return own.get.call(this); }, set: own.set });
        return () => Object.defineProperty(owner, name, own);
    });
    const restore = [].concat(trap(HTMLInputElement.prototype, ["value"]), trap(HTMLTextAreaElement.prototype, ["value"]),
        trap(HTMLSelectElement.prototype, ["value", "selectedIndex"]), trap(KeyboardEvent.prototype, ["key", "code", "keyCode", "charCode", "which"]),
        trap(InputEvent.prototype, ["data"]), trap(Node.prototype, ["textContent"]), trap(HTMLElement.prototype, ["innerText"]),
        trap(Element.prototype, ["innerHTML"]));
    const box = fixture();
    try {
        const { measure, attempts, events } = measured();
        measure.listen(box);
        const input = box.querySelector("[name=quantity]"), note = box.querySelector("[name=note]");
        const select = box.querySelector("select"), save = box.querySelector("[name=save]");
        // the trap sees a read
        void input.value; assert.deepEqual(reads, ["value"]); reads.length = 0;
        input.dispatchEvent(new KeyboardEvent("keydown", { key: "4", code: "Digit4", bubbles: true }));
        input.dispatchEvent(new InputEvent("input", { data: "4", bubbles: true }));
        note.dispatchEvent(new KeyboardEvent("keydown", { key: "x", bubbles: true }));
        note.dispatchEvent(new InputEvent("input", { data: "x", bubbles: true }));
        select.dispatchEvent(new Event("change", { bubbles: true }));
        save.dispatchEvent(new PointerEvent("pointerdown", { clientX: 5, clientY: 5, bubbles: true }));
        save.dispatchEvent(new MouseEvent("click", { bubbles: true }));
        // the same events through a proxy that refuses every value, key and text a listener could read
        const refused = new Set(["value", "key", "code", "keyCode", "charCode", "which", "data", "textContent", "innerText", "innerHTML"]);
        const guard = (target) => new Proxy(target, { get(object, name) {
            if (refused.has(name)) throw new Error("read " + String(name));
            const value = Reflect.get(object, name, object);
            return typeof value === "function" ? value.bind(object) : value;
        } });
        measure.input("keydown", guard(input));
        measure.input("input", guard(input));
        measure.pointer(guard(save), 5, 5);
        measure.click(guard(save));
        measure.leave("pagehide");
        assert.deepEqual(reads, [], "nothing of a value, key or text is read: " + reads.join(", "));
        assert.equal(attempts.length, 1);
        const attempt = attempts[0].attributes;
        assert.equal(attempt["moqui.attempt.task"], "EditOrder");
        assert.equal(attempt["moqui.screen.path"], "/qapps/orders", "the server takes none without its page");
        assert.equal(attempt["moqui.attempt.outcome"], "abandoned");
        assert.equal(attempt["moqui.input.keys"], 3);
        assert.equal(attempt["moqui.input.count"], 4);
        assert.equal(attempt["moqui.input.pointer"], 2);
        const clicks = events.filter((event) => event.name === "browser.user_action.click");
        assert.deepEqual(clicks.map((event) => event.attributes["moqui.ui.control"]), ["EditOrder.save", "EditOrder.save"]);
        const abandon = events.find((event) => event.name === "moqui.form.abandon");
        assert.equal(abandon.attributes["moqui.form.name"], "EditOrder");
        assert.equal(abandon.attributes["moqui.input.count"], 4);
        assert.equal(abandon.attributes["moqui.screen.path"], "/qapps/orders");
        assert.equal(JSON.stringify(events).includes("Save"), false, "no label is sent");
    } finally {
        box.remove();
        restore.forEach((undo) => undo());
    }
});

test("an attempt ends when its answer settles, fails with its status, or times out", () => {
    const box = fixture();
    try {
        const input = box.querySelector("[name=quantity]");
        const ok = measured();
        ok.measure.input("input", input);
        ok.clock.advance(100);
        ok.measure.requestStart("POST");
        ok.clock.advance(250);
        ok.measure.requestEnd(200, false);
        ok.clock.advance(200);
        ok.measure.mutation(); // the answer still draws: the 300 ms start again
        ok.clock.advance(299);
        assert.equal(ok.attempts.length, 0, "not settled while the page changes");
        ok.clock.advance(1);
        assert.equal(ok.attempts.length, 1);
        const span = ok.attempts[0];
        assert.equal(span.name, "moqui.attempt");
        assert.equal(span.end - span.start, 850);
        assert.equal(span.attributes["moqui.attempt.outcome"], "ok");
        assert.equal(span.attributes["moqui.attempt.steps"], 1);
        assert.equal(span.attributes["moqui.wait.ms"], 250);
        assert.equal(span.attributes["moqui.active.ms"], 600);
        assert.ok(!ok.events.some((event) => event.name === "moqui.form.abandon"), "a submitted form is not abandoned");

        const failed = measured();
        failed.measure.click(box.querySelector("#create"));
        failed.measure.requestStart("GET");
        failed.measure.requestEnd(500, true);
        failed.clock.advance(300);
        assert.equal(failed.attempts[0].attributes["moqui.attempt.task"], "createOrder");
        assert.equal(failed.attempts[0].attributes["moqui.attempt.outcome"], "failed");
        assert.equal(failed.attempts[0].attributes["moqui.attempt.reason"], "http.500");

        const slow = measured({ timeoutMs: 5000 });
        slow.measure.input("change", input);
        slow.clock.advance(5000);
        assert.equal(slow.attempts[0].attributes["moqui.attempt.outcome"], "timeout");

        const left = measured();
        left.measure.input("input", input);
        left.measure.requestStart("POST");
        left.measure.leave("back");
        assert.equal(left.attempts[0].attributes["moqui.attempt.outcome"], "cancelled");
        assert.equal(left.attempts[0].attributes["moqui.attempt.backtracks"], 1);
    } finally { box.remove(); }
});

test("a click that makes no request ends with the page's change, and input in a form is an attempt at that form", () => {
    const box = fixture();
    try {
        const create = box.querySelector("#create"), save = box.querySelector("[name=save]"), input = box.querySelector("[name=quantity]");
        const outcomes = (run) => run.attempts.map((item) => item.attributes["moqui.attempt.task"] + " " + item.attributes["moqui.attempt.outcome"]);
        const tab = measured();
        tab.measure.click(create);
        tab.measure.mutation();
        tab.clock.advance(300);
        assert.deepEqual(outcomes(tab), ["createOrder ok"]);
        tab.clock.advance(600000);
        assert.equal(tab.attempts.length, 1, "nothing is left open to time out");

        const dialog = measured();
        dialog.measure.click(create);
        dialog.measure.mutation();
        dialog.clock.advance(200);
        dialog.measure.input("input", input);
        dialog.clock.advance(5000);
        dialog.measure.requestStart("POST");
        dialog.measure.requestEnd(200, false);
        dialog.clock.advance(300);
        assert.deepEqual(outcomes(dialog), ["EditOrder ok"]);

        const inForm = measured();
        inForm.measure.click(save);
        inForm.measure.mutation();
        inForm.clock.advance(300);
        const nothing = measured();
        nothing.measure.click(create);
        nothing.clock.advance(600000);
        assert.deepEqual(outcomes(inForm).concat(outcomes(nothing)), [], "a change in a form, and a click that did nothing");
    } finally { box.remove(); }
});

test("nothing is counted of what is typed in a password's field", () => {
    const box = document.createElement("div");
    box.innerHTML = '<form name="AskAgain"><input name="password" type="password"><input name="shown" type="text" autocomplete="current-password">' +
        '<input name="note" type="text"></form>';
    document.body.appendChild(box);
    try {
        const { measure, attempts, events } = measured();
        for (const name of ["password", "shown"]) {
            const field = box.querySelector("[name=" + name + "]");
            measure.input("keydown", field);
            measure.input("input", field);
        }
        measure.leave("pagehide");
        assert.equal(attempts.length + events.length, 0);
        measure.input("keydown", box.querySelector("[name=note]"));
        measure.leave("pagehide");
        assert.equal(attempts[0].attributes["moqui.input.keys"], 1);
    } finally { box.remove(); }
});

test("frustration: rage is 4 presses within 1 s and 24 px, dead a click that changes nothing in 1 s, error one within 1 s of a click", () => {
    const box = fixture();
    try {
        const save = box.querySelector("[name=save]"), input = box.querySelector("[name=quantity]");
        const kinds = (run) => run.events.filter((event) => event.name === "moqui.user_action.frustration")
            .map((event) => event.attributes["moqui.frustration.type"] + " " + (event.attributes["moqui.ui.control"] || ""));
        const rage = measured();
        for (let i = 0; i < 4; i++) { rage.measure.pointer(save, 10 + i * 5, 10); rage.clock.advance(200); }
        assert.deepEqual(kinds(rage), ["rage EditOrder.save"]);
        const spread = measured();
        for (let i = 0; i < 4; i++) { spread.measure.pointer(save, 10 + i * 10, 10); spread.clock.advance(100); }
        const slow = measured();
        for (let i = 0; i < 4; i++) { slow.measure.pointer(save, 10, 10); slow.clock.advance(400); }
        const typing = measured();
        for (let i = 0; i < 6; i++) typing.measure.pointer(input, 10, 10);
        assert.deepEqual(kinds(spread).concat(kinds(slow), kinds(typing)), [], "too far, too slow, or a text field");

        const dead = measured();
        dead.measure.click(save);
        dead.clock.advance(999);
        assert.deepEqual(kinds(dead), []);
        dead.clock.advance(1);
        assert.deepEqual(kinds(dead), ["dead EditOrder.save"]);
        const alive = measured();
        alive.measure.click(save);
        alive.clock.advance(400);
        alive.measure.mutation();
        alive.clock.advance(1000);
        const plain = measured();
        plain.measure.click(box.querySelector("#plain"));
        plain.clock.advance(1000);
        assert.deepEqual(kinds(alive).concat(kinds(plain)), [], "the page changed, or nothing to act on was clicked");

        const error = measured();
        error.measure.click(save);
        error.measure.mutation();
        error.clock.advance(500);
        error.measure.error();
        error.clock.advance(1000);
        error.measure.error();
        assert.deepEqual(kinds(error), ["error EditOrder.save"]);
    } finally { box.remove(); }
});

test("a client event is a log record with its event name and no body, and a control is named by its form and field", () => {
    const record = otlp.event({ time: 2000, name: "moqui.form.abandon", attributes: { "moqui.form.name": "EditOrder", "moqui.input.count": 3 } });
    assert.equal(record.eventName, "moqui.form.abandon");
    assert.equal(record.severityNumber, 9);
    assert.equal(record.body, undefined);
    assert.deepEqual(record.attributes, [{ key: "moqui.form.name", value: { stringValue: "EditOrder" } },
        { key: "moqui.input.count", value: { intValue: "3" } }, { key: "otel.event.name", value: { stringValue: "moqui.form.abandon" } }]);
    assert.deepEqual(["off", "crash", "error", "interaction", "loud", undefined].map(otlp.levelOf), [0, 1, 2, 3, 0, 0]);
    const box = fixture();
    try {
        assert.equal(otlp.controlOf(box.querySelector("[name=quantity]")), "EditOrder.quantity");
        const link = box.querySelector("#create");
        assert.equal(otlp.controlOf(link), "createOrder");
        for (const href of ["/qapps/wiki/Our plan.pdf", "/qapps/orders/DEMO_100000", "/files/report", "https://elsewhere.test/qapps2/a"]) {
            link.setAttribute("href", href);
            assert.equal(otlp.controlOf(link), "", href);
        }
        assert.equal(otlp.controlOf(box.querySelector("#plain")), "");
    } finally { box.remove(); }
});

// ---- private pages (telemetry/private-path) ----

test("a private path is matched by whole segments, under any render mount, and found in a text", () => {
    const pages = otlp.privatePages(["/apps/village", "/threestatic"]);
    for (const url of ["/apps/village", "/qapps/village/Town?room=store", "/apps/village.qvt", "/qapps//village/", "/apps/%76illage",
        "/menuData/qapps/village", "/threestatic/js/hud.mjs", location.origin + "/qapps/village"]) assert.equal(pages.has(url), true, url);
    for (const url of ["/apps/villages", "/apps/village-old", "/apps/orders/village", "/village", "/apps", "/qapps/orders?back=/qapps/village",
        "/threestatics/a.js"]) assert.equal(pages.has(url), false, url);
    assert.equal(pages.named("at walk (https://town.example/threestatic/js/town.mjs:12:5)"), true);
    assert.equal(pages.named("GET /qapps/village failed"), true);
    assert.equal(pages.named("GET /apps/villages failed"), false);
    assert.equal(pages.named(undefined), false);
    assert.equal(otlp.privatePages(undefined).has("/apps/village"), false);
});

test("nothing is recorded on a private page, of the way to it or of what names it, and a replay ends there for good", async () => {
    const config = document.getElementById("moqui-config");
    const previous = { url: location.href, config: config.textContent, request: moqui.request, fetch: window.fetch, token: moqui.sessionToken,
        loadScript: moqui.loadScript, rrweb: window.rrweb, info: console.info };
    config.textContent = JSON.stringify({ rum: { sampleRatio: 1, errorSampleRatio: 1, replay: true, replaySampleRatio: 1 },
        clientTelemetry: { level: "interaction", privatePaths: ["/apps/village", "/threestatic"] } });
    const sent = [], asked = [], waiting = [];
    let emit = null, recordings = 0, disposed = 0;
    const box = fixture();
    box.addEventListener("click", (event) => event.preventDefault());
    const link = box.querySelector("#create"), input = box.querySelector("[name=quantity]");
    const click = (href) => { link.setAttribute("href", href); link.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true })); };
    const type = () => input.dispatchEvent(new InputEvent("input", { data: "4", bubbles: true }));
    const load = (tag) => new Promise((resolve, reject) => {
        moqui.request = (url, options) => { asked.push({ url, options }); return new Promise((answer) => waiting.push(() => answer({ status: 200 }))); };
        const script = document.createElement("script");
        script.src = "/js/WebrootRum.js?" + tag; script.onload = () => { script.remove(); resolve(); }; script.onerror = reject;
        document.head.appendChild(script);
    });
    const answered = async () => { waiting.splice(0).forEach((answer) => answer()); for (let i = 0; i < 4; i++) await Promise.resolve(); };
    const traced = () => !!(asked[asked.length - 1].options && asked[asked.length - 1].options.headers || {}).traceparent;
    // what a flush sends, read before anything else can send
    const flushed = (path) => { sent.length = 0; moqui.rum.flush(); return sent.filter((item) => item.url === path).map((item) => JSON.parse(item.body)); };
    const recorded = () => { sent.length = 0; moqui.rum.flush(); return sent.filter((item) => item.url !== "/rum/replay").map((item) => item.body).join("\n"); };
    try {
        window.fetch = (url, init) => { sent.push({ url, body: init.body }); return Promise.resolve({ ok: true, status: 200 }); };
        moqui.sessionToken = "token-1"; moqui.loadScript = () => Promise.resolve(); console.info = () => {};
        window.rrweb = { record(options) { recordings++; emit = options.emit; return () => { disposed++; }; } };
        history.replaceState(null, "", "/qapps/orders");
        await load("private-enter");
        await Promise.resolve(); await Promise.resolve();
        assert.equal(moqui.rum.replayStatus.state, "recording");
        emit({ type: 4, timestamp: 1000, data: { href: "/qapps/orders" } });

        // enter: with a form filled in, an attempt open and a request under way
        type();
        moqui.request("/apps/orders/list");
        assert.equal(traced(), true);
        moqui.rum.navigate("/qapps/village/Town");
        assert.equal(moqui.rum.measure.current(), null, "the open attempt is forgotten");
        const chunks = sent.filter((item) => item.url === "/rum/replay").map((item) => JSON.parse(item.body));
        assert.deepEqual(chunks.map((chunk) => chunk.url), ["/qapps/orders"], "what was recorded before is sent");
        moqui.request("/menuData/qapps/village/Town");
        assert.equal(traced(), false, "also before the address changes");
        history.replaceState(null, "", "/qapps/village/Town");
        assert.equal(moqui.rum.replayStatus.state + " " + moqui.rum.replayStatus.reason, "stopped private page");
        assert.equal(disposed, 1);

        // act
        type(); click("/qapps/orders/createOrder");
        moqui.request("/apps/orders/list");
        assert.equal(traced(), false);
        moqui.rum.error(new TypeError("in the town"), "test");
        assert.equal(moqui.rum.event("browser.user_action.click", { "moqui.ui.control": "door" }), false);
        assert.equal(moqui.rum.beginTask("orders:EditOrder/abcd"), undefined);
        await answered();
        moqui.rum.navigate("/qapps/village/Map");
        assert.equal(recorded(), "", "nothing is queued");

        // leave, for a neighbour with a longer name
        moqui.rum.navigate("/apps/villages");
        history.replaceState(null, "", "/apps/villages");
        assert.equal(recorded(), "", "nor of the way out");
        click("/qapps/village/Town");
        assert.equal(moqui.rum.measure.current(), null, "a link to the town is no click to tell of");
        moqui.request("/apps/village/Town/hud");
        assert.equal(traced(), false);
        const behind = new TypeError("behind the page");
        behind.stack = "TypeError: behind the page\n    at walk (" + location.origin + "/threestatic/js/town.mjs:12:5)";
        moqui.rum.error(behind, "test");
        click("/qapps/orders/createOrder");
        moqui.request("/apps/villages/list");
        assert.equal(traced(), true);
        moqui.rum.error(new TypeError("a neighbour"), "test");
        await answered();
        moqui.rum.measure.leave("pagehide");
        const told = recorded();
        assert.equal(/\/[a-z]?apps\/village(?![\w-])|threestatic|behind the page|in the town/.test(told), false, told);
        for (const text of ["/apps/villages/list", "a neighbour", "createOrder", "moqui.attempt"]) assert.ok(told.includes(text), text);
        emit({ type: 3, timestamp: 2000, data: {} });
        assert.deepEqual(flushed("/rum/replay"), [], "the replay does not go on");
        assert.equal(recordings, 1);

        // a page of another address that has a private one behind it ends its own, once: what the recorder tells after is not kept
        await load("private-behind");
        await Promise.resolve(); await Promise.resolve();
        assert.equal(moqui.rum.replayStatus.state, "recording");
        moqui.rum.endReplay(); moqui.rum.endReplay();
        assert.equal(moqui.rum.replayStatus.state + " " + moqui.rum.replayStatus.reason, "stopped private page");
        assert.equal(disposed, 2);
        emit({ type: 3, timestamp: 3000, data: {} });
        assert.deepEqual(flushed("/rum/replay"), []);

        // a page that opens on a private one records no replay, wherever it goes from there
        history.replaceState(null, "", "/qapps/village");
        await load("private-start");
        await Promise.resolve(); await Promise.resolve();
        history.replaceState(null, "", "/qapps/orders");
        moqui.rum.flush();
        assert.equal(recordings, 2);
        assert.equal(moqui.rum.replayId, undefined);
        moqui.rum.endReplay();
    } finally {
        box.remove();
        history.replaceState(null, "", previous.url);
        config.textContent = previous.config; moqui.request = previous.request; window.fetch = previous.fetch; moqui.sessionToken = previous.token;
        moqui.loadScript = previous.loadScript; window.rrweb = previous.rrweb; console.info = previous.info;
    }
});
