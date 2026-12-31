/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// A form filled in together, and what was saved meanwhile: a page read before or after a save, a room that has not heard of it, and a draft that is
// gone. The page is that of WebrootTogether.room.js.
"use strict";
// The user is out of the room, with a page read anew that has these values, and the room is empty.
const readAnew = async (values) => {
    if (button("together-stop")) await press("together-stop");
    room.anew();
    vm.shown = false;
    await settle();
    vm.first = Object.assign({}, vm.first, values);
    const before = form();
    vm.shown = true;
    await until("the page", () => form() && form() !== before);
    await settle();
    assert.deepEqual(Object.keys(values).map((name) => form().fields[name]), Object.values(values));
};

test("a draft is not shown before the room has what the record has", async () => {
    await bobCame({});
    await toldOfBob();
    await readAnew({ note: "one two new" });
    room.old = false;
    [room.draft.note, room.texts["950-0"], room.record.note] = [["one two three", "950-0"], "one two three", "one two"];
    const before = sets().length;
    await press("together");
    room.deaf = true;
    assert.equal(form().fields.note, "one two new", "a save pressed now takes nothing out of the record");
    const [asked] = await until("the question to the room", () => setsOf("note", before).length && setsOf("note", before));
    assert.deepEqual([asked.line, asked.shows], [[["", "one two new"]], 0]);
    room.deaf = false;
    room.take("me", (told) => client.hear(told), asked);
    await settle();
    assert.equal(form().fields.note, "one two three new");
    assert.ok(!watch.typedNames(form()).includes("note"), "it is no edit of the user's");
    room.old = undefined;
});

test("a longer text saved again by one who was not in the room is what the next change is made in", async () => {
    await readAnew({ note: "Replace the bearing." });
    // the room has the text that was saved before
    room.record.note = room.texts["960-0"] = "The pump hums. Bring a ladder.";
    [room.saved, room.old] = [{ note: [room.texts["960-0"], "960-0"] }, false];
    await press("together");
    const before = sets().length;
    await until("told", () => room.record.note === "Replace the bearing.");
    assert.equal(form().fields.note, "Replace the bearing.");
    assert.ok(!watch.typedNames(form()).includes("note"));
    await type("note", "Replace the bearing. Call first.");
    await allSent();
    assert.deepEqual(typedIn(setsOf("note", before).pop()), [[20, 0, " Call first."]]);
    assert.deepEqual([form().fields.note, room.draft.note[0]], ["Replace the bearing. Call first.", "Replace the bearing. Call first."]);
    room.old = undefined;
});

test("what somebody saved is put in a text that the server does not take, and one that is short again is shared again", async () => {
    await readAnew({ note: "one two" });
    room.old = false;
    await press("together");
    const reads = async (note) => {
        vm.shown = false;
        await settle();
        vm.first = Object.assign({}, vm.first, { note });
        vm.shown = true;
        await until("the page", () => form());
        await settle();
    };
    const told = [];
    const notify = moqui.notifyMessages;
    moqui.notifyMessages = (messages, errors) => told.push(...errors);
    // the server says that both together are too long
    room.refuses = true;
    await type("note", "one two mine");
    await until("refused", () => told.length);
    await reads("one zero two");
    await until("both", () => form().fields.note === "one zero two mine");
    let before = sets().length;
    await allSent();
    await allSent();
    assert.ok(setsOf("note", before).length <= 2, "not again and again");
    // what the user takes out of that stays out
    await type("note", "one two mine");
    await allSent();
    await allSent();
    assert.equal(form().fields.note, "one two mine");

    // one that no message holds is not taken either, and not asked for
    before = sets().length;
    const long = "one two " + "long ".repeat(40000);
    await reads(long);
    await until("both again", () => form().fields.note.length > long.length && form().fields.note.includes("mine"));
    assert.deepEqual([setsOf("note", before).length, watch.state.conflicts.length, told.length], [0, 0, 1]);
    // it is short again, and saved
    moqui.notifyMessages = notify;
    room.refuses = false;
    answer = null;
    await type("note", "short");
    form().submitForm();
    await until("the save", () => answer);
    answer({});
    await until("saved", () => !watch.typedNames(form()).includes("note"));
    await reads("short");
    await until("shared", () => room.record.note === "short");
    await type("note", "short and new");
    await until("the change", () => room.draft.note && room.draft.note[0].includes("and new"));
    room.old = undefined;
});

test("a save answered after the join says which saved value the user had seen", async () => {
    for (const [kept, version] of [["Fence", "970-0"], ["Gate", "971-0"]]) {
        await readAnew({ name: "Fence" });
        room.saved = { name: [kept, version] };
        await type("name", "Wall");
        answer = null;
        form().submitForm();
        await until("the save", () => answer);
        const before = room.log.length;
        await press("together");
        answer({});
        const said = await until("said", () => room.log.slice(before).find(([mark, message]) => mark === "me" && message.form === "saved" && message.of));
        const [seen, saved] = said[1].of.name;
        assert.deepEqual([seen === version, saved], [kept === "Fence", "Wall"], kept);
        await settle();
        document.querySelectorAll("[data-conflict=name] .q-radio").forEach((radio) => radio.click());
        if (button("resolve")) await press("resolve");
    }
    // one that was answered before is told as the user joins, when it went over a value they never saw
    for (const [kept, version] of [["Fence", "972-0"], ["Gate", "973-0"]]) {
        await readAnew({ name: "Fence" });
        await type("name", "Wall");
        answer = null;
        form().submitForm();
        await until("the save", () => answer);
        answer({});
        await until("saved", () => !watch.typedNames(form()).includes("name"));
        [room.saved, room.old] = [{ name: [kept, version] }, false];
        const before = room.log.length;
        await press("together");
        await settle();
        const told = room.log.slice(before).filter(([mark, message]) => mark === "me" && message.form === "saved" && message.of && message.of.name);
        assert.equal(told.length, kept === "Gate" ? 1 : 0, kept);
        room.old = undefined;
    }
});

// The form is sent to be saved; the answer is answer(body).
const save = async () => { answer = null; form().submitForm(); await until("the save", () => answer); };
const isSaved = async (name) => { answer({}); await until("saved", () => !watch.typedNames(form()).includes(name)); };

test("what the user saved is told by its name, also when the room was not there", async () => {
    await readAnew({ note: "one two" });
    room.old = false;
    await press("together");
    await until("told", () => room.saved.note);
    client.open = false;
    room.members.delete("me");
    await type("note", "one two new");
    await save();
    await isSaved("note");
    await type("note", "one two new, and more");
    // the others began on the text before that
    bobNotes([[7, 0, " three"]]);
    let before = sets().length;
    client.open = true;
    await again();
    const [sent] = await until("mine", () => setsOf("note", before).length && setsOf("note", before));
    assert.deepEqual(sent.line.slice(1).map((one) => one.slice(1)), [[[[7, 0, " new"]], "p"], [[[11, 0, ", and more"]]]]);
    assert.deepEqual([typeof sent.saved, sent.shows], ["number", 1], "it is what the record has");
    await until("both", () => /three/.test(form().fields.note) && /new, and more/.test(form().fields.note));

    // the same of saves from before the user was in the room: the texts others may have read, and not one more with each save
    await readAnew({ note: "one two" });
    for (let times = 0; times < 6; times++) {
        await type("note", "one two " + times);
        await save();
        await isSaved("note");
    }
    before = sets().length;
    await press("together");
    const [next] = await until("told", () => setsOf("note", before).length && setsOf("note", before));
    assert.equal(next.line[0][1], "one two");
    assert.ok(next.line.length > 2 && next.line.length < 6, JSON.stringify(next));
    assert.ok(next.line.slice(1).every((one) => one[2] === "p"));
    await until("saved", () => room.saved.note && room.saved.note[0] === "one two 5");

    // one that is on its way is named, and not said to be saved; one that failed is not
    await type("note", "one two six");
    before = sets().length;
    await save();
    await until("sent", () => setsOf("note", before).length);
    assert.ok(setsOf("note", before).every((one) => one.saved === undefined && one.shows === undefined), "nor what the record had");
    before = sets().length;
    answer({ errors: ["no"] });
    await allSent();
    assert.ok(setsOf("note", before).every((one) => one.saved === undefined));
    room.old = undefined;
});

test("what was not taken, as the server had too much to do, goes again with what was typed since", async () => {
    await readAnew({ note: "one" });
    room.old = false;
    await press("together");
    await until("told", () => room.saved.note);
    let before = sets().length;
    room.deaf = true;
    await type("note", "one two");
    const [first] = await until("sent", () => setsOf("note", before).length && setsOf("note", before));
    await type("note", "one two three");
    await allSent();
    assert.equal(setsOf("note", before).length, 1, "one at a time");
    room.deaf = false;
    before = sets().length;
    const timeout = globalThis.setTimeout;
    globalThis.setTimeout = (fn, wait, ...more) => timeout(fn, wait === 5000 ? 10 : wait, ...more);
    client.hear({ form: "busy", field: "note" });
    globalThis.setTimeout = timeout;
    const [sent] = await until("again", () => setsOf("note", before).length && setsOf("note", before));
    assert.equal(sent.line[1][0], first.no, "by the same name");
    await until("all of it", () => room.draft.note && room.draft.note[0] === "one two three");
    await allSent();
    assert.equal(form().fields.note, "one two three");

    // the version a change is made in is not there any more: the texts it is made of go
    delete room.texts[room.draft.note[1]];
    await type("note", "one two three four");
    await until("all of it", () => room.draft.note[0] === "one two three four");
    room.old = undefined;
});

test("another's value taken back is not sent", async () => {
    room.old = false;
    // a save from before the user was in the room, and the other sets a value while it is on its way, and what it had again
    await readAnew({ note: "", name: "Fence" });
    answer = null;
    form().submitForm();
    await until("the save", () => answer);
    await press("together");
    bob({ form: "set", field: "name", value: "Gate", no: 90 });
    await settle();
    answer({});
    await settle();
    assert.equal(form().fields.name, "Gate");
    client.open = false;
    room.members.delete("me");
    bob({ form: "set", field: "name", value: "Fence", no: 91 });
    client.open = true;
    const before = sets().length;
    await again();
    assert.equal(form().fields.name, "Fence");
    await allSent();
    assert.deepEqual(setsOf("name", before), []);
    room.old = undefined;
});

test("a page read before the user's own save tells the room nothing until it is looked at again", async () => {
    // the user is in the room as the save is answered, or without a connection
    for (const here of [true, false]) {
        await readAnew({ note: "one two" });
        room.old = false;
        await press("together");
        await type("note", "one two mine");
        await until("in the draft", () => room.draft.note && room.draft.note[0] === "one two mine");
        answer = null;
        form().submitForm();
        await until("the save", () => answer);
        // it comes with what the record had, and what the user typed goes on in it
        const [before, from] = [form(), room.log.length];
        watch.went = { vm: before, until: watch.now() + 60000 };
        vm.shown = false;
        await settle();
        vm.shown = true;
        await until("the next form", () => form() && form() !== before && form().fields.note === "one two mine");
        await settle();
        client.open = here;
        answer({});
        const said = (kind) => room.log.slice(from).filter(([mark, message]) => mark === "me" && message.form === kind).map(([, message]) => message);
        if (here) await until("saved", () => said("saved").length); else await sleep(30);
        await type("note", "one two mine more");
        client.open = true;
        await again();
        await allSent();
        assert.equal(said("saved").length, here ? 1 : 0);
        assert.ok(said("set").every((one) => one.field !== "note" || one.shows === undefined), "whether another saved over it is not known");
        assert.equal(room.draft.note[0], "one two mine more");
        // the page has that still, so another saved it since
        together.looked(watch.partOf(form()));
        const { line, shows } = await until("told", () => said("set").find((one) => one.field === "note" && one.shows !== undefined));
        assert.equal(typeof shows === "number" ? line[shows][1] : shows, "one two");
    }
    room.old = undefined;
});

test("what the user saved is said to be saved when the page that is read after it has it", async () => {
    for (const has of [true, false]) {
        await readAnew({ name: "Fence" });
        room.old = false;
        await press("together");
        await type("name", "Wall");
        await until("in the draft", () => room.draft.name && room.draft.name[0] === "Wall");
        answer = null;
        form().submitForm();
        await until("the save", () => answer);
        const from = room.log.length;
        const read = async () => { const before = form(); vm.shown = false; await settle(); vm.shown = true; await until("the page", () => form() && form() !== before); await settle(); };
        await read();
        client.open = false;
        answer({});
        await sleep(30);
        client.open = true;
        const said = () => room.log.slice(from).filter(([mark, message]) => mark === "me" && message.form === "saved" && "name" in message.fields).length;
        await again();
        assert.equal(said(), 0, "it is not known yet");
        // with another's save after it the page has that
        if (has) vm.first = Object.assign({}, vm.first, { name: "Wall" });
        await read();
        await again();
        assert.equal(said() > 0, has);
        assert.equal(form().fields.name, "Wall", "the draft has it");
    }
    room.old = undefined;
});

test("what was typed for a draft that is gone goes in what was saved since", async () => {
    // the draft that is gone had it, or not
    for (const arrives of [true, false]) {
        await readAnew({ note: "one two" });
        room.old = false;
        await press("together");
        await until("told", () => room.saved.note);
        room.deaf = !arrives;
        let before = sets().length;
        await type("note", "one two mine");
        await until("sent", () => setsOf("note", before).length);
        const gone = room.id;
        // the page is read again meanwhile
        form().fieldsOriginal.note = "one big two";
        room.anew();
        room.deaf = false;
        before = sets().length;
        await again();
        const [sent] = await until("again", () => setsOf("note", before).length && setsOf("note", before));
        assert.deepEqual([sent.line[0], sent.shows], [["", "one two"], "one big two"], "arrives: " + arrives);
        assert.ok(sent.line.slice(1).some(([name]) => String(name).startsWith(gone + "/")), "by its name there");
        await until("both", () => form().fields.note === "one big two mine");
        assert.equal(room.draft.note[0], "one big two mine");
    }
    room.old = undefined;
});

test("what the user chose when asked is told: what they keep over the record says so, once", async () => {
    await readAnew({ note: "one two three" });
    room.old = false;
    await type("note", "one two three mine");
    // another saved it meanwhile
    const before = form();
    vm.shown = false;
    await settle();
    vm.first = Object.assign({}, vm.first, { note: "one three" });
    vm.shown = true;
    await until("the page", () => form() && form() !== before);
    const choose = async (at) => {
        await until("the question", () => $("[data-conflict=note]"));
        document.querySelectorAll("[data-conflict=note] .q-radio")[at].click();
        await settle();
        await press("resolve");
        await until("no question", () => !$("[data-conflict=note]"));
    };
    if (!$("[data-conflict=note]")) watch.conflict(form(), "note", { value: "one two three mine", text: "one two three mine", label: "Note", typed: true });
    await choose(0);
    assert.equal(form().fields.note, "one two three mine");
    const from = sets().length;
    await press("together");
    const [sent] = await until("told", () => setsOf("note", from).length && setsOf("note", from));
    assert.ok(sent.line.some((one) => one[2] === "k"), JSON.stringify(sent));
    await until("in the draft", () => room.draft.note && /mine/.test(room.draft.note[0]));
    const next = sets().length;
    await type("note", form().fields.note + "!");
    await until("the next", () => setsOf("note", next).length);
    assert.ok(!JSON.stringify(setsOf("note", next)).includes('"k"'));
    room.old = undefined;
});

test("what was saved of a draft that is gone says nothing of the next, which may have the same versions", async () => {
    await readAnew({ note: "one" });
    room.old = false;
    room.draft.note = [room.texts["998-0"] = "one two", "998-0"];
    await press("together");
    await until("theirs", () => form().fields.note === "one two");
    answer = null;
    form().submitForm();
    await until("the save", () => answer);
    answer({});
    await until("saved", () => !watch.typedNames(form()).includes("note"));
    room.anew();
    room.draft.note = [room.texts["998-0"] = "one two more", "998-0"];
    // nor when the user comes back to it once more
    const before = room.log.length;
    for (let times = 0; times < 2; times++) {
        await again();
        await until("theirs", () => form().fields.note === "one two more");
    }
    assert.deepEqual(room.log.slice(before).filter(([mark, message]) => mark === "me" && message.form === "saved"), []);
    room.old = undefined;
});

test("a value of one who is gone goes with the draft that is gone", async () => {
    await readAnew({ day: "" });
    await press("together");
    bob({ form: "set", field: "day", value: "2027-03-04", no: 95 });
    await settle();
    assert.equal(form().fields.day, "2027-03-04");
    room.anew();
    const before = sets().length;
    await again();
    assert.ok(!/\d/.test(form().fields.day), form().fields.day);
    await allSent();
    assert.deepEqual(setsOf("day", before), []);
});

// The page as a part, as what loads a screen is: its text has the first values of the form (vm.has, for the record). what(no) is the
// server's answer to that look, or null for the page as it was when that came.
const asPart = async (what, fn) => {
    const looks = [];
    const text = () => "<p>" + JSON.stringify(vm.has) + "</p>";
    const page = watch.part(vm, "screen");
    vm.has = Object.assign({}, vm.first);
    Object.assign(page, { live: true, load: ++watch.loadNo, ask: { url: "/screen", method: "GET", accept: "text/html" }, text: text(), textAt: watch.now(), at: watch.now() });
    vm.watchTake = async (taken) => { vm.first = JSON.parse(taken.text.slice(3, -4)); vm.shown = false; await vm.$nextTick(); vm.shown = true; };
    screen = async () => {
        const found = new Response(text(), { headers: { "Content-Type": "text/html", "X-Moqui-Watch": "1" } });
        looks.push(vm.has);
        return (await what(looks.length)) || found;
    };
    try { await fn(page, looks); } finally { watch.drop(page); delete vm.watchTake; room.old = undefined; }
};

test("a page read before the user's own save that comes after its answer is not shown: it is looked at again", async () => {
    await readAnew({ note: "one two" });
    room.old = false;
    let go = null;
    await asPart((no) => (no === 1 ? new Promise((resolve) => { go = resolve; }) : null), async (page, looks) => {
        await press("together");
        await type("note", "one two mine");
        await until("in the draft", () => room.draft.note && room.draft.note[0] === "one two mine");
        // another saved the name
        vm.has = Object.assign({}, vm.has, { name: "Bob's" });
        watch.tell(page, { changed: true }, 0);
        await until("the look", () => looks.length === 1 && go);
        answer = null;
        form().submitForm();
        await until("the save", () => answer);
        vm.has = Object.assign({}, vm.has, { note: saves[saves.length - 1].note });
        const from = room.log.length;
        answer({});
        await until("saved", () => !watch.typedNames(form()).includes("note"));
        go();
        await until("the look is over", () => !watch.checking);
        await settle();
        assert.equal(form().fields.note, "one two mine");
        await until("the next", () => looks.length === 2 && form() && form().fields.name === "Bob's");
        assert.equal(form().fields.note, "one two mine");
        assert.ok(!room.log.slice(from).some(([mark, message]) => mark === "me" && message.field === "note" && message.shows !== undefined && (message.line[message.shows] || [])[1] === "one two"), "the room is told of no older text");
    });
});

test("a page that is to be looked at for the user's own save, and is refused, is asked for once", async () => {
    await readAnew({ note: "one two" });
    room.old = false;
    await asPart(() => new Response("no", { status: 403 }), async (page, looks) => {
        await press("together");
        page.passed = true;
        // what the record has is still to be told
        Array.from(together.shares.values())[0].tell.add("name");
        for (let times = 0; times < 5; times++) {
            bob({ form: "set", field: "name", value: "Bob " + times, no: 200 + times });
            await sleep(30);
        }
        assert.equal(looks.length, 1);
        // after the next save once more
        page.passed = true;
        bob({ form: "set", field: "name", value: "Bob", no: 210 });
        await until("the next", () => looks.length === 2);
        // and when the page was loaded before that look was answered
        const load = ++watch.loadNo;
        watch.answered({ part: page, load, ask: page.ask }, { text: page.text, headers: new Headers({ "X-Moqui-Watch": "1" }) });
        bob({ form: "set", field: "name", value: "Bob's", no: 211 });
        await until("the next", () => looks.length === 3);
    });
});

test("what another chose stays for the user who goes on alone, also when they are not offered it", async () => {
    bob({ form: "set", field: "wood", value: "e5", no: 80 });
    await until("theirs", () => form().fields.wood === "e5");
    await press("together-stop");
    await searchWood("ee");
    assert.equal(form().fields.wood, "e5");
});

test("lines that the user saved are not another's when the record ends them in its own way", async () => {
    await readAnew({ note: "one" });
    await type("note", "one\ntwo");
    const before = form();
    watch.goesOn(before, Object.assign({}, before.fields));
    await type("note", "one\ntwo three");
    vm.shown = false;
    await settle();
    vm.first = Object.assign({}, vm.first, { note: "one\r\ntwo" });
    vm.shown = true;
    await until("the next form", () => form() && form() !== before);
    await settle();
    assert.deepEqual([form().fields.note, watch.state.conflicts.length], ["one\ntwo three", 0]);
});
