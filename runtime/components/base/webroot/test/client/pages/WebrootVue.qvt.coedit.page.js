// m-coedit's provider, in the page. Was js/WebrootVue.qvt.coedit.test.js.
// The page already has crypto.getRandomValues, which lib0 reads when the Tiptap bundle loads.
const T = globalThis.Tiptap;
const { Y } = T;
const coedit = moqui.coedit;

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const b64 = coedit.toBase64;
const unb64 = coedit.fromBase64;

// a notification client: what was sent (copies), the listeners by topic, the state listeners, and the open flag
function fakeClient() {
    return {
        sent: [], listeners: {}, stateFns: [], open: false,
        send(message) { this.sent.push(JSON.parse(JSON.stringify(message))); if (this.onSend) this.onSend(message); return this.open; },
        registerListener(topic, fn) {
            (this.listeners[topic] = this.listeners[topic] || []).push(fn);
            return () => { this.listeners[topic] = this.listeners[topic].filter((other) => other !== fn); };
        },
        onState(fn) { this.stateFns.push(fn); return () => { this.stateFns = this.stateFns.filter((other) => other !== fn); }; },
        isOpen() { return this.open; },
        setOpen(open) { this.open = open; this.stateFns.slice().forEach((fn) => fn(open ? "open" : "closed")); },
        deliver(message) { (this.listeners[message.topic] || []).slice().forEach((fn) => fn(message, this)); },
        ofKind(kind) { return this.sent.filter((message) => message.collab === kind); }
    };
}

// an editor's side: a doc, its awareness and a provider on a client
function editor(client, extra) {
    const doc = new Y.Doc();
    const awareness = new T.Awareness(doc);
    const seen = { statuses: [], access: [], saved: [], fallback: [] };
    const provider = new coedit.Provider(Object.assign({ client, docKey: "WikiPage:100023", doc, awareness, lib: T, batchMs: 5,
        onStatus: (status) => seen.statuses.push(status), onAccess: (canEdit) => seen.access.push(canEdit),
        onSaved: (message) => seen.saved.push(message), onFallback: (info) => seen.fallback.push(info) }, extra));
    const done = () => { provider.destroy(); awareness.destroy(); doc.destroy(); };
    return { doc, awareness, provider, seen, done, last: () => seen.statuses[seen.statuses.length - 1] };
}

// The server of the protocol for a doc: a Y.Doc, the clients joined, joined with its diff and state vector, an update applied,
// acknowledged and sent to the others, awareness passed on, peer frames on join and leave.
function fakeServer(options) {
    const opts = options || {};
    const doc = new Y.Doc();
    const members = new Map(); // client id -> {fake, userId, name, awareness}
    const topic = "collab:WikiPage:100023";
    const toAll = (message, except) => members.forEach((member, id) => { if (id !== except) member.fake.deliver(Object.assign({ topic }, message)); });
    return {
        doc, members,
        attach(fake, userId, name) {
            fake.onSend = (message) => {
                const from = message.client;
                if (message.collab === "join") {
                    const peers = Array.from(members.entries()).map(([client, member]) => ({ client, userId: member.userId, name: member.name, awareness: member.awareness }));
                    members.set(from, { fake, userId, name, awareness: message.awareness });
                    fake.deliver({ topic, type: "joined", client: from, canEdit: opts.canEdit !== false,
                        update: b64(Y.encodeStateAsUpdate(doc, unb64(message.sv))), sv: b64(Y.encodeStateVector(doc)), peers });
                    toAll({ type: "peer", client: from, userId, name, awareness: message.awareness, joined: true }, from);
                } else if (message.collab === "update") {
                    Y.applyUpdate(doc, unb64(message.update));
                    fake.deliver({ topic, type: "ack", client: from, id: message.id });
                    toAll({ type: "update", client: from, update: message.update }, from);
                } else if (message.collab === "awareness") {
                    toAll({ type: "awareness", client: from, update: message.update }, from);
                } else if (message.collab === "leave") {
                    const member = members.get(from);
                    members.delete(from);
                    if (member) toAll({ type: "peer", client: from, userId: member.userId, name: member.name, awareness: member.awareness, joined: false });
                }
            };
        }
    };
}

const paragraphs = (doc) => doc.getXmlFragment("default").toString();
const typeParagraph = (doc, text) => {
    const fragment = doc.getXmlFragment("default");
    const paragraph = new Y.XmlElement("paragraph");
    paragraph.insert(0, [new Y.XmlText(text)]);
    fragment.push([paragraph]);
};

test("base64 of binary updates round trips, with btoa and without it", () => {
    const sizes = [0, 1, 2, 3, 4, 255, 0x8000 + 7, 70000];
    // The page has no Node Buffer. This is the same standard base64 the Node assertion compared against,
    // and it is what the library calls when btoa is missing.
    const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    const toB64 = (bytes) => {
        let out = "";
        for (let i = 0; i < bytes.length; i += 3) {
            const n = (bytes[i] << 16) | ((bytes[i + 1] || 0) << 8) | (bytes[i + 2] || 0);
            out += alphabet[(n >> 18) & 63] + alphabet[(n >> 12) & 63]
                + (i + 1 < bytes.length ? alphabet[(n >> 6) & 63] : "=")
                + (i + 2 < bytes.length ? alphabet[n & 63] : "=");
        }
        return out;
    };
    const fromB64 = (text) => {
        const clean = String(text || "").replace(/=+$/, "");
        const bytes = [];
        for (let i = 0; i < clean.length; i += 4) {
            const take = (at) => at < clean.length ? alphabet.indexOf(clean[at]) : 0;
            const n = (take(i) << 18) | (take(i + 1) << 12) | (take(i + 2) << 6) | take(i + 3);
            bytes.push((n >> 16) & 255);
            if (i + 2 < clean.length) bytes.push((n >> 8) & 255);
            if (i + 3 < clean.length) bytes.push(n & 255);
        }
        return new Uint8Array(bytes);
    };
    const savedBuffer = globalThis.Buffer;
    globalThis.Buffer = {
        from(input, encoding) {
            if (encoding === "base64") return fromB64(input);
            const bytes = input instanceof Uint8Array ? input : new Uint8Array(input);
            return { toString(enc) { return enc === "base64" ? toB64(bytes) : ""; } };
        }
    };
    const withoutBtoa = (fn) => {
        const btoa = globalThis.btoa, atob = globalThis.atob;
        delete globalThis.btoa;
        delete globalThis.atob;
        if (typeof globalThis.btoa === "function" || typeof globalThis.atob === "function") throw new Error("btoa is still there");
        try { return fn(); } finally { globalThis.btoa = btoa; globalThis.atob = atob; }
    };
    try {
    for (const size of sizes) {
        const bytes = new Uint8Array(size);
        for (let i = 0; i < size; i++) bytes[i] = (i * 151 + 7) & 255;
        const text = b64(bytes);
        assert.equal(text, globalThis.Buffer.from(bytes).toString("base64"), "size " + size);
        assert.deepEqual(Array.from(unb64(text)), Array.from(bytes));
        assert.equal(withoutBtoa(() => b64(bytes)), text);
        assert.deepEqual(Array.from(withoutBtoa(() => unb64(text))), Array.from(bytes));
    }
    assert.equal(unb64("").length, 0);
    } finally {
        if (savedBuffer === undefined) delete globalThis.Buffer; else globalThis.Buffer = savedBuffer;
    }
});

test("a user's caret color is a #rrggbb of the id, the same each time", () => {
    assert.match(coedit.userColor("EX_JOHN_DOE"), /^#[0-9a-f]{6}$/);
    assert.equal(coedit.userColor("EX_JOHN_DOE"), coedit.userColor("EX_JOHN_DOE"));
    assert.match(coedit.userColor(""), /^#[0-9a-f]{6}$/);
});

test("the provider listens on the topic, joins when the socket opens, and applies the server's diff then sends its own", async () => {
    const client = fakeClient();
    const server = fakeServer();
    typeParagraph(server.doc, "From the server");
    const ed = editor(client);
    try {
        // written before the join (offline): it goes in the exchange
        typeParagraph(ed.doc, "Mine");
        ed.provider.start();
        assert.equal(client.listeners["collab:WikiPage:100023"].length, 1);
        assert.equal(client.sent.length, 0, "nothing goes while the socket is not open");
        assert.equal(ed.last().state, "connecting");
        server.attach(client, "EX_JOHN_DOE", "John Doe");
        client.setOpen(true);
        const join = client.ofKind("join")[0];
        assert.equal(join.doc, "WikiPage:100023");
        assert.equal(join.client, ed.provider.clientId);
        assert.equal(join.awareness, ed.doc.clientID);
        assert.ok(join.sv);
        // joined: our diff went as update 1, the server applied it and acknowledged it
        const updates = client.ofKind("update");
        assert.equal(updates.length, 1);
        assert.equal(updates[0].id, 1);
        assert.equal(paragraphs(ed.doc), paragraphs(server.doc));
        assert.match(paragraphs(ed.doc), /From the server/);
        assert.match(paragraphs(ed.doc), /Mine/);
        assert.deepEqual(ed.seen.access, [true]);
        assert.deepEqual(ed.last(), { state: "synced", peers: [], pending: 0 });
        // the local awareness went once joined
        assert.equal(client.ofKind("awareness").length, 1);
    } finally {
        ed.done();
    }
});

test("local edits within the batch time go as one update, pending until acknowledged; another client's ack is not ours", async () => {
    const client = fakeClient();
    const ed = editor(client);
    try {
        client.open = true;
        ed.provider.start();
        const topic = "collab:WikiPage:100023";
        const join = client.ofKind("join")[0];
        // a joined of another editor of the same user is not ours
        client.deliver({ topic, type: "joined", client: "other", canEdit: false, update: b64(Y.encodeStateAsUpdate(new Y.Doc())), sv: b64(new Uint8Array([0])), peers: [] });
        assert.equal(ed.last().state, "connecting");
        client.deliver({ topic, type: "joined", client: join.client, canEdit: true, update: b64(Y.encodeStateAsUpdate(new Y.Doc())), sv: b64(new Uint8Array([0])), peers: [] });
        assert.equal(client.ofKind("update").length, 0, "an empty document has no diff to send");
        const text = ed.doc.getText("t");
        text.insert(0, "a");
        text.insert(1, "b");
        text.insert(2, "c");
        assert.equal(ed.last().state, "saving");
        await sleep(30);
        const updates = client.ofKind("update");
        assert.equal(updates.length, 1, "three transactions, one message");
        assert.equal(updates[0].id, 1);
        const copy = new Y.Doc();
        Y.applyUpdate(copy, unb64(updates[0].update));
        assert.equal(copy.getText("t").toString(), "abc");
        assert.deepEqual(ed.last(), { state: "saving", peers: [], pending: 1 });
        client.deliver({ topic, type: "ack", client: "other", id: 1 });
        assert.equal(ed.last().pending, 1);
        client.deliver({ topic, type: "ack", client: join.client, id: 1 });
        assert.deepEqual(ed.last(), { state: "synced", peers: [], pending: 0 });
        // a second batch is message 2
        text.insert(3, "d");
        await sleep(30);
        assert.deepEqual(client.ofKind("update").map((message) => message.id), [1, 2]);
        // a remote update applies and is not sent back
        const remote = new Y.Doc();
        Y.applyUpdate(remote, Y.encodeStateAsUpdate(ed.doc));
        remote.getText("t").insert(0, ">");
        client.deliver({ topic, type: "update", client: "someone", update: b64(Y.encodeStateAsUpdate(remote, Y.encodeStateVector(ed.doc))) });
        assert.equal(text.toString(), ">abcd");
        await sleep(30);
        assert.equal(client.ofKind("update").length, 2);
        // our own update coming back on the topic is not applied twice (and would be harmless)
        client.deliver({ topic, type: "update", client: join.client, update: client.ofKind("update")[1].update });
        assert.equal(text.toString(), ">abcd");
        remote.destroy();
        copy.destroy();
    } finally {
        ed.done();
    }
});

test("peers come and go, the others' awareness applies and their carets go with them", async () => {
    const client = fakeClient();
    const ed = editor(client);
    const other = new Y.Doc();
    const otherAwareness = new T.Awareness(other);
    try {
        client.open = true;
        ed.provider.start();
        const topic = "collab:WikiPage:100023";
        const me = client.ofKind("join")[0].client;
        client.deliver({ topic, type: "joined", client: me, canEdit: true, update: b64(Y.encodeStateAsUpdate(new Y.Doc())), sv: b64(new Uint8Array([0])),
            peers: [{ client: "c-ann", userId: "EX_ANN", name: "Ann", awareness: other.clientID }, { client: me, userId: "EX_ME", name: "Me", awareness: ed.doc.clientID }] });
        assert.deepEqual(ed.last().peers, [{ client: "c-ann", userId: "EX_ANN", name: "Ann", edits: true }]);
        otherAwareness.setLocalStateField("user", { name: "Ann", color: "#e53935" });
        client.deliver({ topic, type: "awareness", client: "c-ann", update: b64(T.encodeAwarenessUpdate(otherAwareness, [other.clientID])) });
        assert.deepEqual(ed.awareness.getStates().get(other.clientID).user, { name: "Ann", color: "#e53935" });
        client.deliver({ topic, type: "peer", client: "c-bob", userId: "EX_BOB", name: "Bob", awareness: 77, joined: true });
        assert.deepEqual(ed.last().peers.map((peer) => peer.name), ["Ann", "Bob"]);
        client.deliver({ topic, type: "peer", client: "c-ann", userId: "EX_ANN", name: "Ann", awareness: other.clientID, joined: false });
        assert.deepEqual(ed.last().peers.map((peer) => peer.name), ["Bob"]);
        // an agent is named with whom it works for and its section, also when that is one who is here
        client.deliver({ topic, type: "peer", client: "agent:k", userId: "EX_BOB", name: "Bob", agent: "Dev", section: "Tasks", awareness: null, canEdit: true, joined: true });
        assert.deepEqual(ed.last().peers.map((peer) => [peer.name, peer.edits, peer.agent]), [["Bob", true, undefined], ["Bob", true, "Dev"]]);
        assert.equal(moqui.agentLabel("Dev", "Bob", false) + "|" + moqui.agentLabel("Dev", "Bob", true) + "|" + moqui.agentLabel("Dev", null, false), "Dev for Bob|Dev for you|Dev");
        // whom it works for stands apart from the name that it gave itself, however long that is
        assert.deepEqual(moqui.agentParts("Bob, please wait", "Bob", false), ["", "Bob, please wait", " for Bob"]);
        client.deliver({ topic, type: "peer", client: "agent:k", userId: "EX_BOB", name: "Bob", awareness: null, joined: false });
        assert.equal(ed.last().peers.length, 1);
        assert.equal(ed.awareness.getStates().has(other.clientID), false, "Ann's caret is gone");
        // a local caret change goes as an awareness frame of our state only
        const before = client.ofKind("awareness").length;
        ed.awareness.setLocalStateField("cursor", { anchor: 1 });
        await sleep(30);
        const frames = client.ofKind("awareness");
        assert.equal(frames.length, before + 1);
        const check = new T.Awareness(new Y.Doc());
        T.applyAwarenessUpdate(check, unb64(frames[frames.length - 1].update), "test");
        assert.deepEqual(check.getStates().get(ed.doc.clientID), { cursor: { anchor: 1 } });
        check.destroy();
        // saved is told to the host
        client.deliver({ topic, type: "saved", versionName: "3", userId: "EX_BOB", name: "Bob" });
        assert.deepEqual(ed.seen.saved.map((message) => message.versionName), ["3"]);
    } finally {
        otherAwareness.destroy();
        other.destroy();
        ed.done();
    }
});

test("read-only: canEdit false sends no diff and no edits, and a 403 after the join makes it read-only", async () => {
    const client = fakeClient();
    const server = fakeServer({ canEdit: false });
    const ed = editor(client);
    try {
        server.attach(client, "EX_GUEST", "Guest");
        typeParagraph(ed.doc, "not sent");
        client.open = true;
        ed.provider.start();
        assert.equal(client.ofKind("update").length, 0);
        assert.equal(ed.last().state, "readonly");
        assert.deepEqual(ed.seen.access, [false]);
        typeParagraph(ed.doc, "nor this");
        await sleep(30);
        assert.equal(client.ofKind("update").length, 0);
    } finally {
        ed.done();
    }
    const client2 = fakeClient();
    const ed2 = editor(client2);
    try {
        fakeServer().attach(client2, "EX_ANN", "Ann");
        client2.open = true;
        ed2.provider.start();
        assert.equal(ed2.last().state, "synced");
        const me = ed2.provider.clientId;
        client2.deliver({ topic: "collab:WikiPage:100023", type: "error", client: "other", code: 403, message: "not yours" });
        assert.equal(ed2.last().state, "synced", "another client's error is not ours");
        client2.deliver({ topic: "collab:WikiPage:100023", type: "error", client: me, code: 403, message: "The page is locked" });
        assert.equal(ed2.last().state, "readonly");
        assert.deepEqual(ed2.seen.access, [true, false]);
    } finally {
        ed2.done();
    }
});

test("the right to edit is given and taken away while the document is open, without losing what others wrote", async () => {
    const client = fakeClient();
    const server = fakeServer();
    const ed = editor(client);
    try {
        server.attach(client, "EX_ANN", "Ann");
        client.open = true;
        ed.provider.start();
        const access = (canEdit, to) => client.deliver({ topic: "collab:WikiPage:100023", type: "access", client: to || ed.provider.clientId, canEdit });
        access(false, "other");
        assert.equal(ed.last().state, "synced", "another client's right");
        access(false);
        assert.equal(ed.last().state, "readonly");
        const joins = client.ofKind("join").length;
        typeParagraph(server.doc, "meanwhile");
        access(true);
        assert.equal(client.ofKind("join").length, joins + 1);
        assert.equal(ed.last().state, "synced");
        assert.ok(paragraphs(ed.doc).includes("meanwhile"));
        assert.deepEqual(ed.seen.access, [true, false, true]);
    } finally {
        ed.done();
    }
});

test("one who follows what the others write is one who edits from the first change on, which the watch is told of", async () => {
    const client = fakeClient();
    let wrote = 0;
    const told = [];
    const watch = moqui.watch;
    moqui.watch = { wrote: (key, still) => told.push([key, still]), leftDocument: (key) => told.push([key, false]) };
    const ed = editor(client, { follows: true, onWrote: () => wrote++ });
    try {
        fakeServer().attach(client, "EX_ANN", "Ann");
        client.open = true;
        ed.provider.start();
        assert.equal(client.ofKind("join")[0].follows, true);
        const peer = (more) => client.deliver(Object.assign({ topic: "collab:WikiPage:100023", type: "peer", client: "bob", userId: "EX_BOB", name: "", awareness: 9, joined: true }, more));
        peer({ canEdit: true, follows: true });
        assert.deepEqual(ed.last().peers.map((one) => [one.name, one.edits]), [[moqui.t("Someone"), false]], "one not named to this user");
        peer({ canEdit: false, follows: false });
        assert.equal(ed.last().peers[0].edits, false);
        peer({ canEdit: true, follows: false });
        assert.equal(ed.last().peers[0].edits, true);
        // and from their first change, before a frame says so
        peer({ canEdit: true, follows: true });
        assert.equal(ed.last().peers[0].edits, false);
        const theirs = new Y.Doc();
        typeParagraph(theirs, "theirs");
        client.deliver({ topic: "collab:WikiPage:100023", type: "update", client: "bob", update: b64(Y.encodeStateAsUpdate(theirs)) });
        assert.equal(ed.last().peers[0].edits, true);
        theirs.destroy();
        assert.equal(wrote, 0);
        typeParagraph(ed.doc, "mine");
        typeParagraph(ed.doc, "more");
        assert.equal(wrote, 1);
        assert.deepEqual(told[0], ["WikiPage:100023", undefined]);
        client.setOpen(false);
        client.setOpen(true);
        assert.equal(client.ofKind("join")[1].follows, false);
    } finally {
        ed.done();
        moqui.watch = watch;
    }
    assert.deepEqual(told[told.length - 1], ["WikiPage:100023", false], "left");
});

test("an error answering the join, or no answer, is a fallback; a 409 after it joins again, three times at most", async () => {
    for (const code of [404, 500]) {
        const client = fakeClient();
        const ed = editor(client);
        try {
            client.open = true;
            ed.provider.start();
            client.deliver({ topic: "collab:WikiPage:100023", type: "error", client: ed.provider.clientId, code, message: "no such page" });
            assert.deepEqual(ed.seen.fallback, [{ reason: "server", code, message: "no such page", joined: false }]);
            assert.equal(ed.last().state, "failed");
            assert.equal(client.ofKind("leave").length, 1);
            // nothing more is taken
            client.setOpen(false);
            client.setOpen(true);
            assert.equal(client.ofKind("join").length, 1);
        } finally {
            ed.done();
        }
    }
    const quiet = fakeClient();
    const timed = editor(quiet, { joinTimeoutMs: 10 });
    try {
        quiet.open = true;
        timed.provider.start();
        await sleep(40);
        assert.deepEqual(timed.seen.fallback.map((info) => info.reason), ["timeout"]);
    } finally {
        timed.done();
    }
    const client = fakeClient();
    const ed = editor(client);
    try {
        fakeServer().attach(client, "EX_ANN", "Ann");
        client.open = true;
        ed.provider.start();
        const me = ed.provider.clientId;
        for (let i = 0; i < 3; i++) client.deliver({ topic: "collab:WikiPage:100023", type: "error", client: me, code: 409, message: "conflict" });
        assert.equal(client.ofKind("join").length, 4);
        assert.equal(ed.seen.fallback.length, 0);
        client.deliver({ topic: "collab:WikiPage:100023", type: "error", client: me, code: 409, message: "conflict" });
        assert.deepEqual(ed.seen.fallback.map((info) => info.code), [409]);
    } finally {
        ed.done();
    }
});

test("offline edits merge when the socket reopens: the join sends the state vector and the diff goes", async () => {
    const client = fakeClient();
    const server = fakeServer();
    const ed = editor(client);
    try {
        server.attach(client, "EX_ANN", "Ann");
        client.open = true;
        ed.provider.start();
        typeParagraph(ed.doc, "online");
        await sleep(30);
        assert.equal(paragraphs(server.doc), paragraphs(ed.doc));
        client.setOpen(false);
        assert.equal(ed.last().state, "offline");
        typeParagraph(ed.doc, "offline");
        // someone else wrote meanwhile
        typeParagraph(server.doc, "elsewhere");
        await sleep(30);
        const sentBefore = client.ofKind("update").length;
        client.setOpen(true);
        const joins = client.ofKind("join");
        assert.equal(joins.length, 2);
        const sv = Y.decodeStateVector(unb64(joins[1].sv));
        assert.ok(sv.get(ed.doc.clientID) > 0, "the state vector has our edits");
        assert.equal(client.ofKind("update").length, sentBefore + 1, "the offline edit went in the exchange");
        assert.equal(paragraphs(server.doc), paragraphs(ed.doc));
        assert.match(paragraphs(ed.doc), /elsewhere/);
        assert.match(paragraphs(ed.doc), /offline/);
        assert.equal(ed.last().state, "synced");
    } finally {
        ed.done();
    }
});

test("two editors through the server converge on concurrent edits, and leave tells the other", async () => {
    const server = fakeServer();
    typeParagraph(server.doc, "Seed");
    const clientA = fakeClient();
    const clientB = fakeClient();
    server.attach(clientA, "EX_ANN", "Ann");
    server.attach(clientB, "EX_BOB", "Bob");
    const a = editor(clientA);
    const b = editor(clientB);
    try {
        clientA.open = true;
        clientB.open = true;
        a.provider.start();
        b.provider.start();
        assert.deepEqual(a.last().peers.map((peer) => peer.name), ["Bob"]);
        assert.deepEqual(b.last().peers.map((peer) => peer.name), ["Ann"]);
        const textA = a.doc.getXmlFragment("default").get(0).get(0);
        const textB = b.doc.getXmlFragment("default").get(0).get(0);
        textA.insert(0, "Ann: ");
        textB.insert(4, " from Bob");
        textA.insert(textA.length, "!");
        await sleep(30);
        assert.equal(paragraphs(a.doc), paragraphs(b.doc));
        assert.equal(paragraphs(a.doc), paragraphs(server.doc));
        // both edits are there; A's "!" and Bob's " from Bob" went at one place, and Yjs orders such inserts by client id
        assert.ok(["Ann: Seed! from Bob", "Ann: Seed from Bob!"].includes(textA.toString()), textA.toString());
        const converged = textA.toString();
        assert.equal(a.last().pending, 0);
        // the last batch goes before leave
        textB.insert(0, "x");
        b.provider.destroy();
        const kinds = clientB.sent.map((message) => message.collab);
        assert.deepEqual(kinds.slice(-2), ["update", "leave"]);
        assert.equal(textA.toString(), "x" + converged);
        assert.deepEqual(a.last().peers, []);
        assert.equal(clientB.listeners["collab:WikiPage:100023"].length, 0, "the listener is gone");
    } finally {
        a.done();
        b.done();
    }
});

test("an awareness user is a new object of its known fields: a JSON __proto__ sets nothing, a color only a color", () => {
    const given = JSON.parse('{"__proto__":{"colorLight":"red;background-image:url(//evil.example/x)"},"color":"#123456","name":"Mallory","avatarUrl":"https://evil.example/a.png"}');
    const out = coedit.cleanUser(given, { name: "Ann Example", userId: "EX_ANN" }, 5);
    assert.equal(Object.getPrototypeOf(out), Object.prototype);
    assert.deepEqual(Object.keys(out).sort(), ["color", "name"]);
    assert.equal(out.colorLight, undefined, "nothing inherited");
    assert.equal(out.name, "Ann Example");
    assert.equal(out.color, "#123456");
    const bad = coedit.cleanUser({ color: "red;x", colorLight: "#12345633" }, null, 9);
    assert.equal(bad.name, "");
    assert.ok(coedit.COLOR.test(bad.color) && bad.color !== "red;x");
    assert.equal(bad.colorLight, "#12345633");
});

test("a peer's awareness frame changes its own state only, not another's caret", async () => {
    const client = fakeClient();
    const ed = editor(client);
    try {
        fakeServer().attach(client, "EX_ANN", "Ann");
        client.open = true;
        ed.provider.start();
        // two others: mal (awareness 77) and vic (awareness 88), as their peer frames say
        const topic = "collab:WikiPage:100023";
        client.deliver({ topic, type: "peer", client: "mal", userId: "EX_MAL", name: "Mal", awareness: 77, joined: true });
        client.deliver({ topic, type: "peer", client: "vic", userId: "EX_VIC", name: "Vic", awareness: 88, joined: true });
        const statesOf = (clientID, user) => {
            const doc = new Y.Doc();
            doc.clientID = clientID;
            const awareness = new T.Awareness(doc);
            awareness.setLocalState({ user });
            return { doc, awareness };
        };
        const vic = statesOf(88, { name: "Vic", color: "#43a047" });
        client.deliver({ topic, type: "awareness", client: "vic", update: b64(T.encodeAwarenessUpdate(vic.awareness, [88])) });
        assert.equal(ed.awareness.getStates().get(88).user.name, "Vic");
        // mal's frame carries its own state and one it made for vic: only its own applies
        const mal = statesOf(77, { name: "Mal", color: "#e53935" });
        T.applyAwarenessUpdate(mal.awareness, T.encodeAwarenessUpdate(statesOf(88, { name: "Vic (forged)", color: "#000000" }).awareness, [88]), "forge");
        client.deliver({ topic, type: "awareness", client: "mal", update: b64(T.encodeAwarenessUpdate(mal.awareness, [77, 88])) });
        assert.equal(ed.awareness.getStates().get(77).user.name, "Mal");
        assert.equal(ed.awareness.getStates().get(88).user.name, "Vic");
        assert.equal(ed.awareness.getStates().get(88).user.color, "#43a047");
        // nor may it remove vic's: a frame of vic's entry alone from mal is nothing
        T.removeAwarenessStates(mal.awareness, [88], "forge");
        client.deliver({ topic, type: "awareness", client: "mal", update: b64(T.encodeAwarenessUpdate(mal.awareness, [88])) });
        assert.ok(ed.awareness.getStates().has(88));
        // a frame from a client no peer frame named is nothing too
        client.deliver({ topic, type: "awareness", client: "nobody", update: b64(T.encodeAwarenessUpdate(vic.awareness, [88])) });
        assert.equal(coedit.ownAwareness(new Uint8Array([5, 1]), 1), null, "not an update");
    } finally {
        ed.done();
    }
});

test("a caret that comes before the frame that says whose it is, as from another server, is shown once that comes", () => {
    const client = fakeClient();
    const ed = editor(client);
    const topic = "collab:WikiPage:100023";
    const other = new Y.Doc();
    other.clientID = 88;
    const awareness = new T.Awareness(other);
    try {
        fakeServer().attach(client, "EX_ANN", "Ann");
        client.open = true;
        ed.provider.start();
        const move = (anchor) => {
            awareness.setLocalState({ user: { name: "Vic", color: "#43a047" }, cursor: { anchor } });
            client.deliver({ topic, type: "awareness", client: "vic", update: b64(T.encodeAwarenessUpdate(awareness, [88])) });
        };
        const peer = (more) => client.deliver(Object.assign({ topic, type: "peer", client: "vic", userId: "EX_VIC", name: "Vic", awareness: 88, joined: true }, more));
        move(1);
        move(2);
        assert.equal(ed.awareness.getStates().has(88), false, "nobody's yet");
        peer();
        assert.deepEqual(ed.awareness.getStates().get(88).cursor, { anchor: 2 });
        // one who left before that is not shown, nor when another comes with their client's name
        peer({ joined: false });
        move(3);
        peer({ joined: false });
        peer();
        assert.equal(ed.awareness.getStates().has(88), false);
    } finally {
        ed.done(); awareness.destroy(); other.destroy();
    }
});

test("rejoin false joins again with the same doc while the room's seed is the same, and falls back when it was seeded again", () => {
    const client = fakeClient();
    const ed = editor(client, { rejoin: false });
    const topic = "collab:WikiPage:100023";
    try {
        client.open = true;
        ed.provider.start();
        const me = ed.provider.clientId;
        client.deliver({ topic, type: "joined", client: me, canEdit: true, update: "", sv: "", peers: [], seed: "s1", hash: "h1" });
        assert.deepEqual(ed.provider.joinedInfo, { seed: "s1", hash: "h1" });
        // a 429 keeps the member: joined again with the same doc, the same seed answered
        client.deliver({ topic, type: "error", client: me, code: 429, message: "too many updates; slow down" });
        assert.equal(client.ofKind("join").length, 2);
        client.deliver({ topic, type: "joined", client: me, canEdit: true, update: "", sv: "", peers: [], seed: "s1" });
        assert.equal(ed.seen.fallback.length, 0);
        // the room closed and was seeded again: another seed is a fallback, past the join, before anything merges
        client.deliver({ topic, type: "error", client: me, code: 409, message: "join the document first" });
        client.deliver({ topic, type: "joined", client: me, canEdit: true, update: "", sv: "", peers: [], seed: "s2" });
        assert.deepEqual(ed.seen.fallback, [{ reason: "server", code: 410, message: "the room was seeded again", joined: true }]);
    } finally {
        ed.done();
    }
});

test("a page's picture is shown from its own address, while the shared document, its HTML and a copied piece keep _attachments/x.png", async () => {
    const picture = (name) => "data:image/svg+xml," + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><title>' + name + "</title></svg>");
    const doc = new Y.Doc();
    const awareness = new T.Awareness(doc);
    const image = new Y.XmlElement("image");
    image.setAttribute("src", "_attachments/x%201.png");
    image.setAttribute("alt", "The shelf");
    const other = new Y.XmlElement("image");
    other.setAttribute("src", picture("own"));
    typeParagraph(doc, "Read it");
    doc.getXmlFragment("default").push([image, other]);
    const host = document.createElement("div");
    document.body.appendChild(host);
    const app = Vue.createApp({
        data: () => ({ collab: { doc, awareness, user: { name: "Ann", color: "#1e88e5" } } }),
        methods: { imageSource(src) { const name = moqui.markdown.attachmentName(src); return name && picture(name); } },
        template: '<m-rich-text ref="rich" :collab="collab" :image-source="imageSource"></m-rich-text>'
    });
    app.use(Quasar);
    Object.entries(moqui.qvt.components).forEach(([name, component]) => app.component(name, component));
    const vm = app.mount(host);
    try {
        for (let i = 0; i < 200 && !vm.$refs.rich.editor; i++) await sleep(10);
        const editor = vm.$refs.rich.editor;
        const shown = () => Array.from(host.querySelectorAll(".ProseMirror img")).map((el) => [el.getAttribute("src"), el.getAttribute("alt")]);
        assert.deepEqual(shown(), [[picture("x 1.png"), "The shelf"], [picture("own"), null]]);
        const saved = '<img src="_attachments/x%201.png" alt="The shelf">';
        assert.ok(editor.getHTML().includes(saved), editor.getHTML());
        // copied and pasted over it, as the browser does
        const at = editor.state.doc.firstChild.nodeSize;
        editor.commands.setNodeSelection(at);
        const copied = editor.view.serializeForClipboard(editor.state.selection.content()).dom.innerHTML;
        assert.ok(copied.includes('src="_attachments/x%201.png"') && !copied.includes(picture("x 1.png")), copied);
        editor.view.pasteHTML(copied);
        assert.ok(paragraphs(doc).includes('src="_attachments/x%201.png"'), paragraphs(doc));
        // another address of the image is shown as that one's
        editor.chain().setNodeSelection(at).updateAttributes("image", { src: "_attachments/y.png" }).run();
        assert.equal(shown()[0][0], picture("y.png"));
        const text = paragraphs(doc);
        assert.ok(text.includes("_attachments/y.png") && !text.includes("x%201") && !text.includes(picture("y.png")), text);
    } finally {
        app.unmount();
        host.remove();
        awareness.destroy();
        doc.destroy();
    }
    const named = ["_attachments/a.png", "./_attachments/a%2Bb+c.png", "_attachments/50%.png", "_attachments/", "_attachments/a/b.png", "x/_attachments/a.png", "https://example.com/_attachments/a.png", null];
    assert.deepEqual(named.map(moqui.markdown.attachmentName), ["a.png", "a+b+c.png", "50%.png", null, null, null, null, null]);
});
