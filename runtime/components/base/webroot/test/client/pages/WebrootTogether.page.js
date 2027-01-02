/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// A form filled in together: two pages of it come to the same values whatever order they type and hear in, what one types is
// never the other's own, and a save is everyone's.
"use strict";
test("two pages come to the same values, whatever order they type and hear in", async () => {
    const source = await script;
    // a number in sequence that looks like chance, the same each run
    let seed = 7;
    const chance = (below) => { seed = (seed * 1103515245 + 12345) % 2147483648; return seed % below; };
    const pages = ["a", "b", "c"].map((mark) => {
        const page = { mark, out: [], in: [], listeners: [] };
        const stub = { on: true, tab: "tab-" + mark, now: () => 0, visible: () => true, partOf: () => null, control: () => null, state: { people: [], conflicts: [] }, formNow: (form) => form, textOf: () => "", drawPeople() {}, offered() {}, anyDialog: () => false,
            typedNames: (form) => Object.keys(form.fields).filter((name) => form.fields[name] !== form.fieldsOriginal[name] && !(form.watchAuto_ && form.watchAuto_[name] === form.fields[name])),
            saved(form, values) { Object.assign(form.fieldsOriginal, values); }, conflict(form, name) { page.asked = name; },
            client: { isOpen: () => true, registerListener(topic, fn) { page.listeners.push(fn); }, onState() {}, send(message) { page.out.push(JSON.parse(JSON.stringify(message))); } } };
        const root = { moqui: { watch: stub, t: (text) => text, thousandSeparator: ",", decimalSeparator: "." }, Vue };
        new Function("globalThis", source)(root);
        page.together = root.moqui.together;
        page.form = { coEdit: KEY + " " + RECORD, fields: { name: "", kind: null, note: "first, last." }, fieldsOriginal: { name: "", kind: null, note: "first, last." } };
        page.together.start();
        page.together.add(page.form);
        page.together.begin(RECORD);
        page.set = (name, value) => { page.form.fields[name] = value; page.together.changed(page.form); };
        page.flush = () => page.together.shares.forEach((share) => page.together.flush(share));
        // one frame to the server, or one from it
        page.step = (way) => {
            if (way && page.out.length) room.take(mark, (message) => page.in.push(message), page.out.shift());
            else if (!way && page.in.length) { const message = page.in.shift(); page.listeners.forEach((fn) => fn(Object.assign({ tab: stub.tab, key: KEY }, message))); page.together.changed(page.form); }
        };
        return page;
    });
    const words = ["first", "last"];
    for (let round = 0; round < 1500; round++) {
        const page = pages[chance(3)];
        const act = chance(10);
        if (act < 2) page.set("name", "text" + chance(5));
        else if (act === 2) {
            // a word at the start of another, or at the end
            const text = page.form.fields.note;
            const starts = Array.from(text.matchAll(/\w+/g), (found) => found.index);
            const [at, word] = [starts[chance(starts.length + 1)], page.mark + round];
            page.set("note", at === undefined ? text + " " + word : text.slice(0, at) + word + " " + text.slice(at));
            words.push(word);
        }
        else if (act === 3) page.set("kind", ["x", "y", null][chance(3)]);
        else if (act < 6) page.flush();
        else page.step(act < 8);
    }
    for (let round = 0; round < 5000 && pages.some((page) => page.in.length || page.out.length || round < 3); round++) pages.forEach((page) => { page.flush(); page.step(true); page.step(false); });
    pages.forEach((page) => page.together.leave(Array.from(page.together.shares.values())[0]));
    const [a, b, c] = pages.map((page) => page.form.fields);
    assert.deepEqual(b, a);
    assert.deepEqual(c, a);
    assert.equal(a.name, room.draft.name[0]);
    assert.equal(a.note, room.draft.note[0]);
    assert.ok(words.length > 100, "words typed: " + words.length);
    assert.deepEqual(a.note.match(/\w+/g).sort(), words.slice().sort(), "every word is there, once");
    assert.ok(room.log.length > 100, "they did type: " + room.log.length);
    assert.ok(pages.every((page) => !page.asked), "nobody is asked about what they typed together");
    room.reset();
});

test("what two made of one text is put together: each change where it belongs, and nothing twice", () => {
    const { merge } = together;
    const base = "The quick brown fox jumps over the lazy dog.";
    [
        ["The very quick brown fox jumps over the lazy dog.", "The quick brown fox jumps over the lazy cat.", "The very quick brown fox jumps over the lazy cat."],
        // both changed the ends, and what lies between is there once
        ["A quick brown fox jumps over the lazy dog!", "The quick red fox jumps over a lazy dog.", "A quick red fox jumps over a lazy dog!"],
        // in one word, and one into what the other took out
        ["The quick brown fox jumped over the lazy dog.", "The quick brown fox jumps over the lazy dogs.", "The quick brown fox jumped over the lazy dogs."],
        ["The quick brown fox really jumps over the lazy dog.", "The quick dog.", "The quick really dog."],
        ["The dog.", "The quick brown fox jumps over the lazy old dog.", "The old dog."],
        ["", base + " More.", "More."],
        [base, base + "x", base + "x"],
        ["The quick brown \u{1F98A} jumps over the lazy dog.", "The quick brown fox jumps over the lazy \u{1F436}.", "The quick brown \u{1F98A} jumps over the lazy \u{1F436}."]
    ].forEach(([mine, theirs, all]) => assert.equal(merge(base, mine, theirs), all));
    // a long text changed at its start and its end by one, in its middle by the other
    const lines = Array.from({ length: 3000 }, (_, at) => "line " + at + " of the text");
    const [mine, theirs, both] = [lines.slice(), lines.slice(), lines.slice()];
    mine[1] = both[1] = "mine"; mine[2998] = both[2998] = "mine too"; theirs[1500] = both[1500] = "theirs";
    const began = performance.now();
    assert.equal(merge(lines.join("\n"), mine.join("\n"), theirs.join("\n")), both.join("\n"));
    assert.ok(performance.now() - began < 1000, "in " + (performance.now() - began) + " ms");
    // both put the same long text, and one much more after it
    const long = lines.join(" ");
    assert.equal(merge("old", long, long + " more".repeat(700)), long + " more".repeat(700));
});

test("a form others share is offered, and what was typed before is taken along or asked about", async () => {
    assert.equal(button("together"), null, "nobody else is there");
    await bobCame({ name: "Bob's", count: "7.25" });
    await type("name", "Mine");
    await type("own", "for me alone");
    await toldOfBob();
    assert.match(button("together-told").textContent, /Editing together: Bob B/);
    assert.equal(form().fields.count, "1,200.5", "nothing before the user joins");
    await press("together");
    assert.equal(form().fields.count, "7.25");
    const asked = await until("the question", () => $("[data-conflict=name]"));
    assert.match(asked.textContent, /Mine: Mine.*Theirs: Bob's/);
    asked.querySelectorAll(".q-radio")[0].click();
    await settle();
    await press("resolve");
    await until("mine is sent", () => sets().some((one) => one.field === "name" && one.value === "Mine"));
    assert.ok(!room.log.some(([, message]) => message.field === "own"), "a field the server does not name stays here");
    assert.equal(room.members.size, 2);
    await until("the dialog closed", () => !$("[data-conflict=name]"));
});

test("folded, the window is a chip, which lies over a dialog with a form that may be edited together", async () => {
    const chips = $(".m-watch-chips");
    const { anyDialog } = watch;
    watch.showPeople(false);
    await settle();
    assert.ok(button("people"));
    watch.anyDialog = () => true;
    together.draw();
    await settle();
    assert.ok(chips.classList.contains("m-watch-chips--over"));
    watch.anyDialog = anyDialog;
    together.draw();
    await settle();
    assert.ok(!chips.classList.contains("m-watch-chips--over"));
    await press("people");
});

test("a value goes as it is the same for all, and what another typed is not the user's own", async () => {
    await type("count", "1,234.5");
    await type("at", "2026-12-24 18:30");
    await until("both", () => sets().filter((one) => ["count", "at"].includes(one.field)).length === 2);
    const last = (name) => sets().filter((one) => one.field === name).pop().value;
    assert.equal(last("count"), "1234.5");
    assert.equal(last("at"), Date.parse("2026-12-24T23:30:00Z"), "the time in New York");
    await type("at", "2026-12-2_ __:__");
    await allSent();
    assert.equal(last("at"), Date.parse("2026-12-24T23:30:00Z"), "half a date is not sent");
    bob({ form: "set", field: "at", value: Date.parse("2026-07-01T12:00:00Z"), no: 3 });
    bob({ form: "set", field: "count", value: "8.5", no: 4 });
    await settle();
    assert.equal(form().fields.at, "2026-07-01 08:00");
    assert.equal(form().fields.count, "8.5");
    assert.ok(!watch.typedNames(form()).includes("count"));
    const before = sets().length;
    await allSent();
    assert.equal(sets().length, before, "what came from them is not sent back");
});

test("two write in one text area at once: both stay, and the user stays where they are in it", async () => {
    const area = () => $("textarea[name=note]");
    bobNotes([[0, 3, "ONE"]], "one two three");
    await until("theirs", () => area().value === "ONE two three");
    await type("note", "ONE two and three");
    area().setSelectionRange(11, 11);
    // before what was typed here is sent
    bobNotes([[0, 0, "Now: "]]);
    await until("both", () => area().value === "Now: ONE two and three");
    assert.deepEqual([area().selectionStart, area().selectionEnd], [16, 16], "after the same word");
    await until("sent", () => room.draft.note[0] === "Now: ONE two and three");
    const sent = sets().filter((one) => one.field === "note");
    assert.ok(sent.every((one) => one.value === undefined), "never as a value");
    assert.deepEqual(typedIn(sent[sent.length - 1]).length, 1, "only what was changed");

    // a character being composed is left alone until it is there
    area().dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true }));
    bobNotes([[22, 0, "!"]]);
    await settle();
    assert.equal(area().value, "Now: ONE two and three");
    area().dispatchEvent(new CompositionEvent("compositionend", { bubbles: true }));
    await until("after it", () => area().value === "Now: ONE two and three!");
    assert.ok(watch.typedNames(form()).includes("note"), "what the user typed in it is theirs until it is saved");
    // not in the way of what the tests after this one look at
    bob({ form: "saved", ok: true, fields: { note: room.draft.note[1] } });
    room.record.note = form().fieldsOriginal.note = form().fields.note;
});

test("a control that depends on another's value waits for theirs", async () => {
    bob({ form: "set", field: "kind", value: "table", no: 5 });
    bob({ form: "set", field: "part", value: "pine", no: 6 });
    await allSent();
    assert.deepEqual([form().fields.kind, form().fields.part], ["table", "pine"]);
    assert.ok(!sets().some((one) => one.field === "part"), "it was not cleared here");
    form().fields.kind = "chair";
    await until("cleared for all", () => sets().some((one) => one.field === "part" && one.value !== "pine"));
});

test("what another chose in a search that offers it on no page of its own stays, with its label, when the user looks at the choices", async () => {
    const before = sets().length;
    bob({ form: "set", field: "wood", value: "z9", no: 11 });
    await until("its label", () => shownWood() === "Zebrawood");
    assert.deepEqual(searches.map((one) => [one.term, one.selected]), [["z9", "z9"]], "asked for once");
    // a field drawn later than the value came
    vm.wooden = false;
    await settle();
    vm.wooden = true;
    await until("its label again", () => wood() && shownWood() === "Zebrawood");
    wood().focus();
    wood().click();
    await until("the first page", () => items().some((item) => item.textContent.trim() === "Beech"));
    await settle();
    assert.deepEqual([form().fields.wood, shownWood()], ["z9", "Zebrawood"]);

    // one this user is not offered at all shows its key, and is no less the choice of who made it
    bob({ form: "set", field: "wood", value: "e5", no: 12 });
    await until("its key", () => shownWood() === "e5" && searches.some((one) => one.selected === "e5"));
    await searchWood("al");
    assert.equal(form().fields.wood, "e5");
    await allSent();
    assert.deepEqual(sets().slice(before).filter((one) => one.field === "wood"), [], "nothing of it is sent as this user's");
    assert.equal(room.draft.wood[0], "e5");

    // the user's own choice goes over it
    items().find((item) => item.textContent.trim() === "Alder").click();
    await until("the user's", () => room.draft.wood[0] === "a1");
    assert.equal(shownWood(), "Alder");
});

test("the field another is in shows their name, in the form and in the window", async () => {
    bob({ form: "focus", field: "count" });
    const box = await until("the mark", () => $("[data-with]"));
    assert.equal(box.getAttribute("data-with"), "Bob B");
    assert.ok(box.querySelector("input[name=count]"));
    assert.match($(".m-watch-person").textContent, /in Count/);
    bob({ form: "focus", field: "" });
    await until("no mark", () => !$("[data-with]"));
    $("input[name=name]").focus();
    await until("where the user is", () => room.log.some(([mark, message]) => mark === "me" && message.form === "focus" && message.field === "name"));
});

test("a save is everyone's, one at a time, and keeps what was typed after it", async () => {
    bob({ form: "saving" });
    await until("told", () => /Bob B is saving/.test(button("together-told").textContent));
    $("#save").click();
    await sleep(50);
    assert.equal(saves.length, 0, "it waits for the other's save");
    bob({ form: "saved", ok: true, fields: Object.fromEntries(Object.entries(room.draft).map(([name, at]) => [name, at[1]])) });
    await settle();
    assert.equal(watch.typedNames(form()).join(), "own", "what they saved is saved here too");

    bob({ form: "set", field: "name", value: "From Bob", no: 7 });
    $("#save").click();
    await until("the save", () => saves.length === 1 && answer);
    assert.equal(saves[0].name, "From Bob");
    bob({ form: "set", field: "name", value: "Later", no: 8 });
    bob({ form: "set", field: "count", value: "9", no: 9 });
    answer({});
    const saved = await until("what was saved", () => room.log.find(([mark, message]) => mark === "me" && message.form === "saved"));
    assert.equal(saved[1].ok, true);
    ["name", "count"].forEach((name) => assert.ok(parseInt(saved[1].fields[name], 10) < parseInt(room.draft[name][1], 10), "not what came after the form was sent"));
    assert.deepEqual(Object.keys(room.draft).sort(), ["count", "name"]);
    assert.equal(form().fields.name, "Later");
});

test("a form made again is still in the room, and one the user leaves keeps what it shows", async () => {
    const joins = () => room.log.filter(([mark, message]) => mark === "me" && message.form === "join").length;
    const before = joins();
    vm.shown = false;
    await settle();
    vm.first = Object.assign({}, vm.first, { name: "Saved" });
    vm.shown = true;
    await until("joined again", () => joins() > before && form() && form().fields.name === "Later");
    assert.equal(form().hasFieldsChanged, true);
    assert.equal(watch.typedNames(form()).length, 0);
    await until("their note", () => form().fields.note === room.saved.note[0]);
    await press("together-stop");
    assert.equal(room.members.has("me"), false);
    bob({ form: "set", field: "name", value: "Without me", no: 10 });
    await settle();
    assert.equal(form().fields.name, "Later");
    assert.ok(watch.typedNames(form()).includes("name"), "it is the user's own now");
});

test("a default text both got is there once, with what the other wrote after it", async () => {
    const text = "Steps:\n1. open the box\n";
    room.texts["900-0"] = text;
    room.draft.note = [text, "900-0"];
    room.record.note = "";
    // as a form drawn just now
    Object.assign(together.of(form()), { known: {}, flying: {}, lines: {} });
    form().fieldsOriginal.note = "";
    form().watchAuto_ = Object.assign({}, form().watchAuto_, { note: "Steps:\n" });
    form().fields.note = "Steps:\n";
    await settle();
    const before = sets().length;
    room.old = true;
    await press("together");
    await until("theirs", () => form().fields.note === text);
    await allSent();
    assert.ok(setsOf("note", before).every((one) => !typedIn(one).length), "nothing of it is sent as typed here");

    // the user stops, the other writes on, and the user comes back
    await press("together-stop");
    room.texts["901-0"] = text + "2. close it\n";
    room.clock = 901;
    room.draft.note = [room.texts["901-0"], "901-0"];
    await press("together");
    await until("theirs again", () => form().fields.note === room.texts["901-0"]);
    await allSent();
    assert.ok(setsOf("note", before).every((one) => !typedIn(one).length), "and nothing the second time");
    room.old = undefined;
});

test("a date goes whole, and one another clears or has half of does not come back", async () => {
    let before = sets().length;
    bob({ form: "set", field: "day", value: "2026-01-05", no: 30 });
    await settle();
    assert.equal(form().fields.day, "2026-01-05");
    bob({ form: "set", field: "day", value: "", no: 31 });
    await allSent();
    assert.equal($("input[name=day]").value, "____-__-__");
    assert.deepEqual(setsOf("day", before), [], "the places of an empty control are nobody's word");
    assert.ok(!watch.typedNames(form()).includes("day"));
    await type("day", "2026-1_-__");
    await allSent();
    assert.deepEqual(setsOf("day", before), [], "nor is half a date");
    await type("day", "2026-10-06");
    await until("the date", () => setsOf("day", before).length);
    await type("day", "____-__-__");
    await until("none", () => setsOf("day", before).length === 2);
    assert.deepEqual(setsOf("day", before).map((one) => one.value), ["2026-10-06", ""]);
    // a date with a time likewise
    before = sets().length;
    await type("at", "____-__-__ __:__");
    await until("cleared", () => setsOf("at", before).length);
    assert.equal(setsOf("at", before)[0].value, null);
});

test("who is back after the others saved sends nothing of theirs, and what was typed meanwhile once", async () => {
    const noted = form().fields.note;
    bobNotes([[0, 0, "Bob's. "]]);
    bob({ form: "set", field: "name", value: "Bob's name", no: 41 });
    await until("theirs", () => form().fields.note === "Bob's. " + noted);
    // they save while the page has no connection, where the user types on
    client.open = false;
    room.members.delete("me");
    await type("note", form().fields.note + "Mine.");
    bob({ form: "saved", ok: true, fields: { note: room.draft.note[1], name: room.draft.name[1] } });
    const before = sets().length;
    client.open = true;
    await again();
    await until("mine", () => setsOf("note", before).length);
    const [mine] = setsOf("note", before);
    const version = room.log.filter(([mark, message]) => mark === "bob" && message.form === "saved").pop()[1].fields.note;
    assert.deepEqual(mine.line, [[version, "Bob's. " + noted], [mine.line[1][0], [[("Bob's. " + noted).length, 0, "Mine."]]]]);
    await allSent();
    assert.deepEqual(setsOf("name", before), [], "theirs is saved, and no word of the user's");
    assert.equal(room.draft.note[0], "Bob's. " + noted + "Mine.");
    assert.ok(!watch.typedNames(form()).includes("name"));
});

test("what does not arrive is sent again, and a draft that is gone gets the user's own", async () => {
    // the socket is open and takes the words, and nobody hears them
    room.deaf = true;
    await type("name", "Mine a");
    await until("sent", () => setsOf("name", 0).some((one) => one.value === "Mine a"));
    await type("name", "Mine ab");
    await until("sent", () => setsOf("name", 0).some((one) => one.value === "Mine ab"));
    room.deaf = false;
    let before = sets().length;
    await again();
    await until("again", () => setsOf("name", before).length);
    assert.equal(form().fields.name, "Mine ab");
    assert.equal(room.draft.name[0], "Mine ab");
    assert.equal($("[data-conflict=name]"), null);
    // a server started anew has no draft
    bob({ form: "set", field: "kind", value: "table", no: 50 });
    await allSent();
    room.anew();
    before = sets().length;
    await again();
    await until("the user's own", () => setsOf("name", before).length && setsOf("note", before).length);
    assert.deepEqual(setsOf("kind", before), [], "the others' is theirs to send");
});

test("a form made again takes nothing out of the draft that others typed", async () => {
    room.record.note = "one two three";
    bobNotes([[0, 0, "Bob again. "]]);
    const all = room.draft.note[0];
    await until("theirs", () => form().fields.note === all);
    const before = sets().length;
    vm.shown = false;
    await settle();
    vm.first = Object.assign({}, vm.first, { note: "one two three" });
    vm.shown = true;
    await until("in the draft again", () => form() && form().fields.note === all);
    await allSent();
    assert.ok(setsOf("note", before).every((one) => !typedIn(one).length));
    assert.equal(room.draft.note[0], all);
});

test("a save that is answered before a change of it is said to be saved in full", async () => {
    room.deaf = true;
    let before = room.log.length;
    await type("name", "Saved now");
    answer = null;
    $("#save").click();
    await until("the save", () => answer);
    assert.equal(saves[saves.length - 1].name, "Saved now");
    room.deaf = false;
    // the change comes before the word that it is saved, whose answer comes after that
    const late = sets().filter((one) => one.field === "name").pop();
    assert.equal(late.value, "Saved now");
    answer({});
    await until("said", () => room.log.slice(before).some(([mark, message]) => mark === "me" && message.form === "saved"));
    room.take("me", (told) => client.hear(told), late);
    await until("said of the name", () => room.log.slice(before).some(([mark, message]) => mark === "me" && message.form === "saved" && message.fields.name));
    assert.ok(!("name" in room.draft));
});

test("a text changed in many places goes as one, and one the server does not take stays the user's", async () => {
    const words = (what) => Array.from({ length: 400 }, (_, at) => what + at).join(" ");
    let before = sets().length;
    await type("note", words("old"));
    await until("the old", () => setsOf("note", before).length && room.draft.note[0] === words("old"));
    before = sets().length;
    await type("note", words("new"));
    await until("the new", () => room.draft.note[0] === words("new"));
    assert.equal(typedIn(setsOf("note", before)[0]).length, 1);
    const told = [];
    const notify = moqui.notifyMessages;
    moqui.notifyMessages = (messages, errors) => told.push(...errors);
    room.refuses = true;
    before = sets().length;
    await type("note", words("new") + " more");
    await until("told", () => told.length);
    assert.match(told[0], /^Note is too long to edit together/);
    await allSent(words("new").length);
    // nor as the user goes on in another field
    await type("own", "for me alone, too");
    await allSent(words("new").length);
    assert.ok(setsOf("note", before).length <= 2, "not again and again");
    assert.equal(form().fields.note, words("new") + " more");
    room.refuses = false;
    moqui.notifyMessages = notify;
    before = sets().length;
    await type("note", words("new") + " more!");
    await until("the rest", () => room.draft.note[0] === words("new") + " more!");

    // one the server would not even read is not waited for
    moqui.notifyMessages = (messages, errors) => told.push(...errors);
    before = [sets().length, told.length];
    await type("note", "long ".repeat(40000));
    await until("told again", () => told.length > before[1]);
    await allSent(words("new").length);
    assert.deepEqual([setsOf("note", before[0]).length, told.length - before[1]], [0, 1]);
    moqui.notifyMessages = notify;
    await type("note", "short");
    await until("the next", () => room.draft.note[0] === "short");
    // two words that have the letters of the one in whose place they came are not letters put in that
    before = sets().length;
    await type("note", "shot and port");
    await until("both words", () => setsOf("note", before).length && room.draft.note[0] === "shot and port");
    assert.deepEqual(typedIn(setsOf("note", before)[0]), [[0, 5, "shot and port"]]);
    await type("note", "short");
    await until("the one again", () => room.draft.note[0] === "short");
    assert.deepEqual(typedIn(setsOf("note", before)[1]), [[0, 13, "short"]]);
});

test("what the others saved while the user was out is taken once, and what the user saved without a connection is not undone", async () => {
    // the user stops, takes the page that the others saved, types on, and is back
    await press("together-stop");
    bobNotes([[5, 0, " and four"]]);
    bob({ form: "saved", ok: true, fields: { note: room.draft.note[1] } });
    vm.shown = false;
    await settle();
    vm.first = Object.assign({}, vm.first, { note: "short and four", name: "From the record" });
    vm.shown = true;
    await until("the page", () => form() && form().fields.note === "short and four");
    await type("note", "short and four mine");
    let before = sets().length;
    await press("together");
    await until("mine", () => room.draft.note && room.draft.note[0] === "short and four mine");
    assert.equal(form().fields.note, "short and four mine");
    assert.deepEqual(setsOf("name", before), []);

    // a save whose word the others do not get, as there is no connection
    await type("name", "Ab");
    await until("sent", () => room.draft.name && room.draft.name[0] === "Ab");
    client.open = false;
    room.members.delete("me");
    await type("name", "Abc");
    answer = null;
    // the button of the save before this one is off for a while
    form().submitForm();
    await until("the save", () => answer);
    answer({});
    await until("saved", () => !watch.typedNames(form()).includes("name"));
    client.open = true;
    await again();
    await until("said", () => room.saved.name && room.saved.name[0] === "Abc" && !room.draft.name);
    assert.equal(form().fields.name, "Abc");
    assert.equal($("[data-conflict=name]"), null);
});

test("a field written in a way this script does not know is left alone", async () => {
    const own = form().fields.day;
    client.hear({ form: "joined", fields: Object.assign({}, FIELDS, { day: "of tomorrow" }), values: { day: ["2027-01-01", "990-0"] }, saved: [], kept: {}, peers: [], saving: null, arrived: null, draft: String(room.id) });
    await settle();
    assert.equal(form().fields.day, own);
    const joins = room.log.filter(([mark, message]) => mark === "me" && message.form === "join");
    assert.deepEqual(joins.pop()[1].kinds.slice().sort(), ["choice", "choices", "date", "instant", "long", "masked", "number", "plain", "text"]);
});

test("what is typed after a save, and what is chosen when asked, goes in the form that is there by then", async () => {
    const before = form();
    // the save is answered, and the screen it names is still to come
    watch.goesOn(before, Object.assign({}, before.fields));
    await type("own", "typed after it");
    watch.conflict(before, "name", { value: "Mine again", text: "Mine again", label: "Name", typed: true });
    vm.shown = false;
    await settle();
    vm.shown = true;
    await until("the next form", () => form() && form() !== before && form().fields.own === "typed after it");
    const asked = await until("the question", () => $("[data-conflict=name]"));
    asked.querySelectorAll(".q-radio")[0].click();
    await settle();
    await press("resolve");
    assert.equal(form().fields.name, "Mine again");
});
