// The suite shell, in the page. Was js/WebrootVue.qvt.shell.test.js.
// WebrootVue.qvt.js starts the Vue app only when the page has #moqui-config plus Vue and Quasar. This page has none of those.
const qvt = moqui.qvt;
const palette = moqui.shellPalette;
const keymap = moqui.keymap;

const sources = [{ group: "Records", label: "Records", prefix: null }, { group: "People", label: "People", prefix: "@" },
    { group: "Rooms", label: "Messages and rooms", prefix: "#" }, { group: "GalleryEnumerations", label: "Enumerations", prefix: "~" },
    { group: "Contacts", label: "Contacts", prefix: "@" }];

test("the palette's prefixes: > actions, : screens, a source's prefix its groups, else everything", () => {
    assert.deepEqual(palette.parse(">  new task", sources), { text: "new task", mode: "actions", prefix: ">", groups: [] });
    assert.deepEqual(palette.parse(":orders", sources), { text: "orders", mode: "screens", prefix: ":", groups: [] });
    assert.deepEqual(palette.parse("@John", sources), { text: "John", mode: "sources", prefix: "@", groups: ["People", "Contacts"] });
    assert.deepEqual(palette.parse("#general", sources), { text: "general", mode: "sources", prefix: "#", groups: ["Rooms"] });
    assert.deepEqual(palette.parse(" ~quasar ", sources), { text: "quasar", mode: "sources", prefix: "~", groups: ["GalleryEnumerations"] });
    assert.deepEqual(palette.parse("  review open  ", sources), { text: "review open", mode: "all", prefix: "", groups: [] });
    assert.deepEqual(palette.parse(null, sources), { text: "", mode: "all", prefix: "", groups: [] });
    // a prefix no source has is text; the longest prefix wins
    assert.equal(palette.parse("!x", sources).mode, "all");
    assert.deepEqual(palette.parse("@@x", sources.concat([{ group: "Twice", prefix: "@@" }])).groups, ["Twice"]);
});

test("screens rank by title: the whole title, its start, word starts, then anywhere; ties keep the menu order", () => {
    assert.equal(palette.score("Orders", "orders"), 0);
    assert.equal(palette.score("Order Detail", "order"), 1);
    assert.equal(palette.score("Sales Order Detail", "ord det"), 2);
    assert.equal(palette.score("Reorder points", "order"), 3);
    assert.equal(palette.score("Customers", "order"), -1);
    assert.equal(palette.score("Anything", ""), 0);
    const list = [{ title: "Reorder points" }, { title: "Customers" }, { title: "Sales Orders" }, { title: "Orders" }, { title: "Order Detail" }];
    assert.deepEqual(palette.rank(list, "order").map((item) => item.title), ["Orders", "Order Detail", "Sales Orders", "Reorder points"]);
    assert.deepEqual(palette.rank(list, "orders").map((item) => item.title), ["Orders", "Sales Orders"]);
    assert.equal(palette.rank(list, "").length, 5);
});

const apps = [
    { name: "Hub", title: "Hub", path: "/qapps/Hub", image: "sym_o_hub", imageType: "icon", menu: [
        { title: "Home", path: "/qapps/Hub/Home", depth: 1 },
        { title: "Contacts", path: "/qapps/Hub/Contacts", image: "sym_o_contacts", imageType: "icon", depth: 1 },
        { title: "Duplicates", path: "/qapps/Hub/Contacts/Duplicates", depth: 2 },
        { title: "Tasks", path: "/qapps/Hub/Tasks", depth: 1 }],
      providers: { quickCreate: [{ kind: "task", label: "Task", icon: "sym_o_task_alt", url: "/qapps/Hub/QuickCreate?kind=task", requiresRecord: false },
          { kind: "activity", label: "Activity", url: "/qapps/Hub/QuickCreate?kind=activity", requiresRecord: true }],
          paletteActions: [{ label: "New event", icon: "sym_o_event", url: "/qapps/Hub/Calendar?new=true" }],
          paletteSources: [{ group: "Records", label: "Records", prefix: null }, { group: "People", label: "People", prefix: "@" }],
          accountMenuItems: [{ label: "Preferences", icon: "sym_o_tune", url: "/qapps/Hub/Settings/Preferences" }],
          notificationTopics: ["ChatterMention"],
          keymaps: [{ scope: "global", keys: [{ keys: "g c", label: "Contacts", url: "/qapps/Hub/Contacts", action: null }] }] } },
    { name: "gallery", title: "Gallery", path: "/qapps/gallery", menu: [{ title: "Widgets", path: "/qapps/gallery/Widgets", depth: 1 }],
      providers: { quickCreate: [{ kind: "galleryNote", label: "Gallery note", url: "/qapps/gallery/QuickNote", requiresRecord: false }],
          paletteActions: [{ label: "Open the widget gallery", url: "/qapps/gallery/Widgets" }],
          paletteSources: [{ group: "GalleryEnumerations", label: "Enumerations", prefix: "~" }, { group: "Records", label: "Records again" }],
          accountMenuItems: [{ label: "Preferences again", url: "/qapps/Hub/Settings/Preferences" }],
          keymaps: [{ scope: "gallery", keys: [{ keys: "g w", label: "Go to the widgets", url: "/qapps/gallery/Widgets" }] }] } }];

test("the openers of a file are those for its extension, one for a name, the current app's first, in sequence order", async () => {
    const before = moqui.webrootVue;
    const opener = (name, label, extensions, more) => Object.assign({ name, label, icon: null, url: "/qapps/" + label, extensions, dialog: false, sequence: null }, more);
    const went = [];
    const vm = moqui.webrootVue = { currentAppName: "Insights", basePath: "/apps", linkBasePath: "/qapps", setUrl: (url) => went.push(url),
        shellData: { apps: [
            { name: "Hub", providers: { fileOpeners: [opener("page", "Page", ["docx", "csv"], { sequence: 20 }), opener("sheet", "Hub/Sheet", ["csv"], { sequence: 5 })] } },
            { name: "Old", providers: {} }, { name: "None" },
            { name: "Insights", providers: { fileOpeners: [opener("sheet", "Insights/Sheet?profileId=P", ["csv", "xlsx"], { sequence: 10 })] } }] } };
    try {
        const source = { kind: "drive", driveId: "D1", path: "a b/rates.csv" };
        const labels = (from, name) => moqui.files.openers(from, name).map((item) => item.label);
        assert.deepEqual(labels(source, "Rates.CSV"), ["Insights/Sheet?profileId=P", "Page"]);
        assert.deepEqual(labels(source, "a.csv/plan.docx"), ["Page"]);
        ["rates", "rates.", "rates.zip", "", null, "csv"].forEach((name) => assert.deepEqual(labels(source, name), []));
        assert.deepEqual(labels(null, "rates.csv"), []);
        assert.equal(moqui.files.opener("page").label, "Page");
        assert.equal(moqui.files.opener("map"), null);
        await moqui.files.open(moqui.files.opener("sheet"), source, { view: "new" });
        await moqui.files.open(moqui.files.opener("page"), null);
        assert.deepEqual(went, ["/qapps/Insights/Sheet?profileId=P&view=new&fileSource=" + encodeURIComponent(JSON.stringify(source)), "/qapps/Page"]);
        vm.currentAppName = "Hub";
        assert.deepEqual(labels(source, "rates.csv"), ["Hub/Sheet", "Page"]);
        // the current app's does not take it, another app's of the same name does
        assert.deepEqual(labels(source, "rates.xlsx"), ["Insights/Sheet?profileId=P"]);
        // the shell's list for the page leaves out another suite's
        vm.suiteApps = vm.shellData.apps.slice(0, 3);
        assert.deepEqual(labels(source, "rates.xlsx"), []);
        delete vm.suiteApps;
        delete vm.shellData;
        assert.deepEqual(labels(source, "rates.csv"), []);
    } finally { moqui.webrootVue = before; }
});

test("the Screens rows are the app roots and their menus with the app and the parent as the subtitle", () => {
    const rows = palette.screens(apps);
    assert.deepEqual(rows.map((row) => row.title), ["Hub", "Home", "Contacts", "Duplicates", "Tasks", "Gallery", "Widgets"]);
    assert.equal(rows[0].url, "/qapps/Hub");
    assert.equal(rows[2].subtitle, "Hub");
    assert.equal(rows[3].subtitle, "Hub › Contacts");
    assert.equal(rows[4].subtitle, "Hub");
    assert.equal(rows[2].image, "sym_o_contacts");
});

test("the groups: Recent before typing; Screens, Saved finds, Actions, then the provider groups, five each with more", () => {
    const labels = { recent: "Recent", screens: "Screens", savedFinds: "Saved finds", actions: "Actions", more: "More" };
    const screens = palette.screens(apps).concat([1, 2, 3, 4, 5, 6].map((n) => ({ title: "Contacts " + n, url: "/qapps/c" + n })));
    const input = { labels, recent: [{ title: "Tasks", url: "/qapps/Hub/Tasks" }], screens,
        savedFinds: [{ title: "My open contacts", url: "/qapps/Hub/Contacts?formListFindId=1" }],
        actions: [{ title: "New contact", url: "/qapps/Hub/Contacts?new=true" }, { title: "New event", url: "/qapps/Hub/Calendar?new=true" }],
        remote: [{ group: "Records", label: "Records", icon: "sym_o_search", rows: [1, 2, 3, 4, 5, 6].map((n) => ({ title: "Contact record " + n, url: "/qapps/r" + n })),
            moreUrl: "/qapps/Hub/Search?q=contact" },
            { group: "People", label: "People", rows: [{ title: "John Doe", subtitle: "Person", url: "/qapps/Hub/Contacts/ContactDetail?partyId=EX_JOHN_DOE" },
                { title: "No link" }] }] };
    const before = palette.groups(palette.parse("", sources), input);
    assert.deepEqual(before.map((group) => group.key), ["recent"]);
    const groups = palette.groups(palette.parse("contact", sources), input);
    assert.deepEqual(groups.map((group) => group.key), ["screens", "savedFinds", "actions", "source:Records", "source:People"]);
    assert.equal(groups[0].rows.length, 5);
    assert.equal(groups[0].rows[0].title, "Contacts");
    // a provider group: its five rows and a last row to the more link; a row without a link is left out
    assert.equal(groups[3].rows.length, 6);
    assert.deepEqual(groups[3].rows[5], { more: true, title: "More: Records", url: "/qapps/Hub/Search?q=contact", icon: "sym_o_arrow_forward", index: 12 });
    assert.equal(groups[3].rows[0].icon, "sym_o_search");
    assert.deepEqual(groups[4].rows.map((row) => row.title), ["John Doe"]);
    // the index of each row in the whole list, for the arrow keys
    assert.deepEqual(palette.rows(groups).map((row) => row.index), Array.from({ length: 14 }, (v, i) => i));
    // the input is not changed
    assert.equal(input.remote[0].rows[0].index, undefined);

    // > is the actions alone, : the screens alone with up to 25 rows, a prefix only its sources' groups
    assert.deepEqual(palette.groups(palette.parse(">", sources), input).map((group) => [group.key, group.rows.length]), [["actions", 2]]);
    assert.deepEqual(palette.groups(palette.parse(">event", sources), input)[0].rows.map((row) => row.title), ["New event"]);
    assert.deepEqual(palette.groups(palette.parse(":contacts", sources), input).map((group) => [group.key, group.rows.length]), [["screens", 7]]);
    assert.deepEqual(palette.groups(palette.parse("@john", sources), input).map((group) => group.key), ["source:People"]);
    assert.deepEqual(palette.groups(palette.parse("zzz", sources), Object.assign({}, input, { remote: [] })), []);
});

test("the palette's Recent: the server's records under their apps' titles to their screens, else the tab's history; a record noted goes first", () => {
    const history = [{ title: "Tasks", url: "/qapps/Hub/Tasks" }];
    const records = [{ app: "Hub", recordEntity: "mantle.party.Party", recordId: "P1", title: "Acme", path: "Contacts/ContactDetail",
        parameters: { partyId: "P1", note: "a b" } }, { app: "Other", recordEntity: "E", recordId: "2", title: "Two", path: "", parameters: {} },
        { app: "Hub", title: "" }];
    const rows = palette.recentRows(records, apps, "/qapps", history);
    assert.deepEqual(rows.map((row) => [row.title, row.subtitle, row.url]), [["Acme", "Hub", "/qapps/Hub/Contacts/ContactDetail?partyId=P1&note=a%20b"],
        ["Two", "Other", "/qapps/Other"]]);
    assert.deepEqual([rows[0].recordEntity, rows[0].recordId, rows[0].image], ["mantle.party.Party", "P1", "sym_o_hub"]);
    // the record of the screen shown is not one to go to
    assert.deepEqual(palette.recentRows(records, apps, "/qapps", history, { entity: "mantle.party.Party", id: "P1" }).map((row) => row.title), ["Two"]);
    // none answered yet, or none listed: the tab's history
    assert.equal(palette.recentRows(null, apps, "/qapps", history), history);
    assert.equal(palette.recentRows([], apps, "/qapps", history), history);
    // the group shows them before any text
    assert.deepEqual(palette.groups(palette.parse("", sources), { recent: rows }).map((group) => group.rows.length), [2]);
    // asked again once a minute old
    assert.equal(palette.recentDue(0, 1000), true);
    assert.equal(palette.recentDue(1000, 60999), false);
    assert.equal(palette.recentDue(1000, 61000), true);
    // a page asks before the palette opens only once the palette was opened in the session
    sessionStorage.removeItem("moqui.palette.used");
    assert.equal(palette.recentUsed(), false);
    assert.equal(palette.recentUsed(true), true);
    sessionStorage.removeItem("moqui.palette.used");
    // a record the tab shows goes first, once; none answered yet stays none
    const noted = palette.recentNoted(records, { app: "Hub", recordEntity: "E", recordId: "2", title: "Two", path: "X", parameters: {} });
    assert.deepEqual(noted.map((record) => [record.title, record.path]), [["Two", "X"], ["Acme", "Contacts/ContactDetail"], ["", undefined]]);
    assert.equal(palette.recentNoted(null, noted[0]), null);
});

test("the current app's switcher groups (its sources with a prefix) lead with no prefix; another app's and a prefix keep their place", () => {
    // the lead groups: the current app's prefixed sources only (Comms' Chat rooms; the gallery's ~)
    assert.deepEqual(palette.leadGroups(apps, "Hub"), ["People"]);
    assert.deepEqual(palette.leadGroups(apps, "gallery"), ["GalleryEnumerations"]);
    assert.deepEqual(palette.leadGroups(apps, "Nowhere"), []);
    // an app that mounts another's screens and declares its sources leads with them (BOSS's Comms, BasicComms' Chat rooms);
    // the app it hides from the launcher is no app of the shell's, so a page under it has no lead
    const boss = [{ name: "Comms", title: "Comms", path: "/qapps/Comms", menu: [], providers: { paletteSources: [{ group: "Messages", label: "Messages and rooms" },
        { group: "Rooms", label: "Chat rooms", prefix: "#" }] } }, { name: "Products", title: "Products", path: "/qapps/Products", menu: [],
        providers: { paletteSources: [{ group: "Products", label: "Product identifiers", prefix: "#" }] } }];
    assert.deepEqual(palette.leadGroups(boss, "Comms"), ["Rooms"]);
    assert.deepEqual(palette.leadGroups(boss, "BasicComms"), []);
    assert.deepEqual(palette.leadGroups(boss, "Products"), ["Products"], "another app's # is its own lead, never Comms'");
    const input = { labels: {}, screens: palette.screens(apps), actions: [], savedFinds: [],
        remote: [{ group: "Records", label: "Records", rows: [{ title: "A record", url: "/qapps/r1" }] },
            { group: "People", label: "People", rows: [{ title: "Hub person", url: "/qapps/p1" }] }] };
    // first, before Screens, so a few letters and Enter open the switcher's first row
    const led = palette.groups(palette.parse("hu", sources), Object.assign({ lead: ["People"] }, input));
    assert.deepEqual(led.map((group) => group.key), ["source:People", "screens", "source:Records"]);
    assert.equal(palette.rows(led)[0].title, "Hub person");
    assert.deepEqual(palette.rows(led).map((row) => row.index), [0, 1, 2]);
    // with no lead (another app current) the order is as before; with a prefix only its groups, lead or not
    assert.deepEqual(palette.groups(palette.parse("hu", sources), input).map((group) => group.key), ["screens", "source:Records", "source:People"]);
    assert.deepEqual(palette.groups(palette.parse("@hu", sources), Object.assign({ lead: ["People"] }, input)).map((group) => group.key), ["source:People"]);
});

const key = (k, extra) => Object.assign({ key: k, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, target: { tagName: "BODY" },
    preventDefault() { this.prevented = true; } }, extra);

test("key texts parse into steps, and a step matches a keydown as the keyboard sends it", () => {
    assert.deepEqual(keymap.parse("Mod+K"), [{ key: "k", ctrl: false, alt: false, shift: false, meta: false, mod: true }]);
    assert.deepEqual(keymap.parse("g c").map((step) => step.key), ["g", "c"]);
    assert.deepEqual(keymap.parse("Ctrl+Shift+A")[0], { key: "a", ctrl: true, alt: false, shift: true, meta: false, mod: false });
    assert.equal(keymap.parse("Esc")[0].key, "escape");
    assert.equal(keymap.parse("Ctrl++")[0].key, "+");
    assert.equal(keymap.parse("Ctrl++")[0].ctrl, true);
    assert.deepEqual(keymap.parse(""), []);
    const [modK] = keymap.parse("Mod+K");
    assert.equal(keymap.matches(modK, key("k", { ctrlKey: true })), true);
    assert.equal(keymap.matches(modK, key("K", { metaKey: true })), true);
    assert.equal(keymap.matches(modK, key("k")), false);
    const [ctrlK] = keymap.parse("Ctrl+K");
    assert.equal(keymap.matches(ctrlK, key("k", { metaKey: true })), false);
    // a letter needs Shift only when the step has it; ? is typed with Shift and matches without saying so
    assert.equal(keymap.matches(keymap.parse("c")[0], key("C", { shiftKey: true })), false);
    assert.equal(keymap.matches(keymap.parse("Shift+C")[0], key("C", { shiftKey: true })), true);
    assert.equal(keymap.matches(keymap.parse("?")[0], key("?", { shiftKey: true })), true);
    assert.equal(keymap.matches(keymap.parse("Esc")[0], key("Escape")), true);
    assert.equal(keymap.format("Mod+K"), keymap.isMac ? "⌘+K" : "Ctrl+K");
});

test("the key map runs a binding, a chord within its time, a screen's scope before the global one, and the input rule", () => {
    keymap.scopes.length = 0;
    keymap.setOverrides(null);
    const ran = [];
    const offGlobal = keymap.registerScope("global", [
        { keys: "Mod+K", action: "palette", label: "Search", notInEditor: true, run: () => { ran.push("palette"); } },
        { keys: "g c", label: "Contacts", run: () => { ran.push("contacts"); } },
        { keys: "c", action: "quickCreate", label: "Create", run: () => { ran.push("create"); } },
        { keys: "x", label: "Unused", run: () => false },
        { keys: "?", action: "help", label: "Keys", run: () => { ran.push("help"); } }]);
    const event = key("k", { ctrlKey: true });
    assert.equal(keymap.handle(event, 1000), true);
    assert.equal(event.prevented, true);
    assert.deepEqual(ran, ["palette"]);
    // g then c: the chord; c alone is the create key
    assert.equal(keymap.handle(key("g"), 2000), true);
    assert.equal(keymap.handle(key("c"), 2500), true);
    assert.equal(keymap.handle(key("c"), 3000), true);
    assert.deepEqual(ran, ["palette", "contacts", "create"]);
    // the chord's time runs out: c is the create key again
    keymap.handle(key("g"), 4000);
    keymap.handle(key("c"), 4000 + keymap.CHORD_MS + 1);
    assert.deepEqual(ran.slice(-1), ["create"]);
    // a binding whose run answers false did not use the key
    const unused = key("x");
    assert.equal(keymap.handle(unused, 9000), false);
    assert.equal(unused.prevented, undefined);
    // a text input keeps single keys, not Ctrl+K; a rich-text editor keeps Ctrl+K too
    ran.length = 0;
    const input = { tagName: "INPUT", type: "text" };
    assert.equal(keymap.handle(key("c", { target: input }), 10000), false);
    assert.equal(keymap.handle(key("?", { shiftKey: true, target: { tagName: "TEXTAREA" } }), 10000), false);
    assert.equal(keymap.handle(key("k", { ctrlKey: true, target: input }), 10000), true);
    assert.equal(keymap.handle(key("k", { ctrlKey: true, target: { tagName: "DIV", isContentEditable: true } }), 10000), false);
    // the code editor is contenteditable too, but its Ctrl+K opens the palette
    const codeEditor = { tagName: "DIV", isContentEditable: true, closest: (selector) => selector === ".cm-editor" ? {} : null };
    assert.equal(keymap.handle(key("k", { ctrlKey: true, target: codeEditor }), 10000), true);
    assert.equal(keymap.handle(key("c", { target: { tagName: "INPUT", type: "checkbox" } }), 10000), true);
    assert.deepEqual(ran, ["palette", "palette", "create"]);
    // a screen's scope wins while it is registered, and its unregister function takes it back
    const offInbox = keymap.registerScope("inbox", [{ keys: "c", action: "compose", label: "Compose", run: () => { ran.push("compose"); } },
        { keys: "g t", label: "Sent", run: () => { ran.push("sent"); } }]);
    keymap.handle(key("c"), 11000);
    keymap.handle(key("g"), 11100);
    keymap.handle(key("t"), 11200);
    keymap.handle(key("g"), 11300);
    keymap.handle(key("c"), 11400);
    assert.deepEqual(ran.slice(-3), ["compose", "sent", "contacts"]);
    offInbox();
    keymap.handle(key("c"), 12000);
    assert.deepEqual(ran.slice(-1), ["create"]);
    // a binding that is off (when) is not tried, and the typed keys wait while the shell says so (a dialog is open)
    keymap.typedBlocked = () => true;
    assert.equal(keymap.handle(key("c"), 13000), false);
    assert.equal(keymap.handle(key("k", { ctrlKey: true }), 13000), true);
    keymap.typedBlocked = null;
    const offWhen = keymap.registerScope("app", [{ keys: "c", label: "Off", when: () => false, run: () => { ran.push("off"); } }]);
    keymap.handle(key("c"), 14000);
    assert.notEqual(ran[ran.length - 1], "off");
    offWhen();
    // the ? overlay lists the bindings with a label, the keys as shown
    const described = keymap.describe();
    assert.deepEqual(described.find((entry) => entry.label === "Search"), { scope: "global", keys: keymap.isMac ? "⌘+K" : "Ctrl+K", label: "Search" });
    assert.equal(described.filter((entry) => entry.scope === "global").length, 5);
    // but no chord whose first key another scope takes alone: it never starts
    const hasContacts = () => keymap.describe().some((entry) => entry.label === "Contacts");
    assert.equal(hasContacts(), true);
    const offOwn = keymap.registerScope("app", [{ keys: "g", label: "Go in", run: () => {} }]);
    assert.equal(hasContacts(), false);
    offOwn();
    assert.equal(hasContacts(), true);
    offGlobal();
    assert.deepEqual(keymap.scopes, []);
});

// F2 (plans/archive/MR-Upgrade-Framework.md): the screen's keys are the elements with data-shortcut that are shown and enabled, in the
// open dialog or else outside dialogs; a key is clicked only when no registered binding used it or started a chord with it, and
// never in a text field.
test("a screen's key clicks its element, last of all the keys, and only in the open dialog while one is open", () => {
    keymap.scopes.length = 0;
    keymap.setOverrides(null);
    const host = document.createElement("div");
    host.innerHTML = '<button id="k-hold" data-shortcut="h"><i class="q-icon">pause</i>Hold<span class="m-kbd m-shortcut">h</span></button>' +
        '<button id="k-again" data-shortcut="h">Again</button><button id="k-close" data-shortcut="c">Close</button>' +
        '<button id="k-release" data-shortcut="R">Release</button><button id="k-off" data-shortcut="z" disabled>Off</button>' +
        '<button id="k-hidden" data-shortcut="q" style="display:none">Hidden</button><input id="k-text" type="text">';
    document.body.appendChild(host);
    const clicked = [];
    host.querySelectorAll("button").forEach((button) => button.addEventListener("click", () => clicked.push(button.id)));
    const ran = [];
    const off = keymap.registerScope("global", [{ keys: "c", action: "quickCreate", label: "Create", run: () => { ran.push("create"); } },
        { keys: "g o", label: "Orders", run: () => { ran.push("orders"); } }]);
    keymap.screenDoc = document;
    try {
        assert.deepEqual(keymap.screenBindings().map((binding) => [binding.keys, binding.label]),
            [["h", "Hold"], ["c", "Close"], ["Shift+r", "Release"]]);
        // the ? list has the screen's keys a registered key does not take
        assert.deepEqual(keymap.describe().filter((entry) => entry.scope === "screen").map((entry) => entry.label), ["Hold", "Release"]);
        assert.equal(keymap.handle(key("h"), 1000), true);
        assert.equal(keymap.handle(key("R", { shiftKey: true }), 1000), true);
        assert.equal(keymap.handle(key("r"), 1000), false);
        // a letter typed alone is the character typed: R with no Shift (Caps Lock, an automation's key) is R; Shift with
        // Caps Lock types r, which is not R; with Ctrl the Shift key counts as before
        assert.equal(keymap.matches(keymap.parse("Shift+r")[0], key("R")), true);
        assert.equal(keymap.matches(keymap.parse("Shift+r")[0], key("r", { shiftKey: true })), false);
        assert.equal(keymap.matches(keymap.parse("r")[0], key("R")), false);
        assert.equal(keymap.matches(keymap.parse("Mod+Shift+k")[0], key("K", { ctrlKey: true, shiftKey: true })), true);
        assert.equal(keymap.matches(keymap.parse("Mod+k")[0], key("K", { ctrlKey: true })), true);
        // under Caps Lock the letter and the Shift key decide: G is g, Shift with Caps Lock is the capital
        const caps = { getModifierState: (name) => name === "CapsLock" };
        assert.equal(keymap.matches(keymap.parse("g")[0], key("G", caps)), true);
        assert.equal(keymap.matches(keymap.parse("Shift+r")[0], key("R", caps)), false);
        assert.equal(keymap.matches(keymap.parse("Shift+r")[0], key("r", Object.assign({ shiftKey: true }, caps))), true);
        // c is the shell's, g starts its chord, a disabled or hidden element has no key, and a text field keeps its typing
        keymap.handle(key("c"), 2000);
        keymap.handle(key("g"), 3000);
        keymap.handle(key("o"), 3100);
        assert.equal(keymap.handle(key("z"), 4000), false);
        assert.equal(keymap.handle(key("q"), 4000), false);
        assert.equal(keymap.handle(key("h", { target: document.getElementById("k-text") }), 5000), false);
        assert.deepEqual(clicked, ["k-hold", "k-release"]);
        assert.deepEqual(ran, ["create", "orders"]);
        // while a dialog is open, its keys and none of the page's
        const dialog = document.createElement("div");
        dialog.className = "q-dialog";
        dialog.innerHTML = '<button id="k-save" data-shortcut="w">Save</button>';
        document.body.appendChild(dialog);
        dialog.querySelector("button").addEventListener("click", () => clicked.push("k-save"));
        assert.equal(keymap.handle(key("h"), 6000), false);
        assert.equal(keymap.handle(key("w"), 6000), true);
        assert.deepEqual(clicked, ["k-hold", "k-release", "k-save"]);
        dialog.remove();
    } finally {
        keymap.screenDoc = null;
        off();
        host.remove();
    }
});

// F5 (plans/archive/MR-Upgrade-Framework.md): a link clicked in a list row keeps the links at its place in every row of the page, those to the
// same screen, with the list's count and page; the record shown is found among them (or a subscreen of one), and the shell's own [ and ]
// go to the one before and after it on the same subscreen, never past the page. A column whose rows link different screens counts the
// links kept; a screen neither in the walk nor its list as it was drops it.
test("a record opened from a list row walks that list's page: where it is of the whole list, and the one before and after it", async () => {
    const walk = moqui.recordWalk;
    const options = qvt.rootOptions({});
    const host = document.createElement("div");
    const row = (id, customer, extra) => '<div class="tr"><div class="td"><form><fieldset><a href="/qapps/app/Order?orderId=' + id + '">' + id + "</a>" +
        "</fieldset></form></div>" + '<div class="td">' + (customer ? '<a href="/qapps/app/Party?partyId=' + customer + '">' + customer + "</a>" : "none") + "</div>" +
        '<div class="td">' + (extra || "") + "</div></div>";
    host.innerHTML = '<div class="table q-table" data-count="212" data-page-index="1" data-page-size="3"><div class="thead"><div class="tr"><div class="th">Order</div></div></div>' +
        '<div class="tbody"><div class="tr first"><div class="td"><a href="/qapps/app/Order?orderId=F">F</a></div></div>' +
        row("O4", "P1", '<a href="/qapps/app/Orders?statusId=X">filter</a>') + row("O5") + row("O6", "P2") +
        '<div class="tr text-weight-bold m-total-row"><div class="td"><a href="/qapps/app/Order?orderId=T">total</a></div></div></div></div>';
    document.body.appendChild(host);
    const links = Array.from(host.querySelectorAll(".tbody a"));
    const at = (text) => links.find((link) => link.textContent === text);
    // the shell, as far as [ and ] use it
    const vm = { labels: Object.assign({}, qvt.shellLabels), recordWalk: null, currentLinkPath: "/qapps/app/Orders", currentParameters: { statusId: "Open" },
        currentLinkUrl: "/qapps/app/Orders?statusId=Open", currentAppQuickCreate: [], notes: [], urls: [],
        addNotify(message) { this.notes.push(message); }, setUrl(url) { this.urls.push(url); }, basePath: "/apps", linkBasePath: "/qapps",
        shellLoadPath(url) { return options.methods.shellLoadPath.call(vm, url); } };
    Object.defineProperty(vm, "recordWalkAt", { get: () => options.computed.recordWalkAt.call(vm) });
    Object.defineProperty(vm, "recordWalkText", { get: () => options.computed.recordWalkText.call(vm) });
    vm.stepRecord = (delta) => options.methods.stepRecord.call(vm, delta);
    const go = (path, parameters) => {
        vm.currentLinkPath = path;
        vm.currentParameters = parameters;
        options.watch.currentLinkUrl.call(vm);
    };
    keymap.scopes.length = 0;
    const off = keymap.registerScope("global", options.methods.shellKeyBindings.call(vm));
    const input = document.createElement("input");
    host.appendChild(input);
    try {
        // a click on the second row's order: the whole list's place
        options.methods.onListLinkClick.call(vm, { button: 0, target: at("O5") });
        assert.deepEqual(vm.recordWalk, { list: "/qapps/app/Orders?statusId=Open", links: ["/qapps/app/Order?orderId=O4", "/qapps/app/Order?orderId=O5",
            "/qapps/app/Order?orderId=O6"], at: 1, offset: 3, total: 212, page: 1, size: 3 });
        assert.deepEqual(walk.load(), vm.recordWalk, "kept for the tab");
        go("/qapps/app/Order", { orderId: "O5" });
        assert.equal(vm.recordWalkText, "5 of 212");
        assert.equal(keymap.handle(key("]"), 1000), true);
        assert.deepEqual(vm.urls, ["/qapps/app/Order?orderId=O6"]);
        go("/qapps/app/Order/Items", { orderId: "O6", tab: "x" });
        assert.equal(vm.recordWalkText, "6 of 212");
        // past the page's last row: the list's next page, read as the terminal's model, and its first record on the same subscreen
        // (round 2); a page the server answers as another, or that opens no such record, is a message
        const request = moqui.request;
        const pages = [];
        let answer = { v: 1, c: [{ t: "section", c: [{ t: "formList", id: "Orders", paging: { index: 2, size: 3, count: 212 }, rows: [
            { cells: [{ t: "link", url: "/apps/app/Party?partyId=P7" }, [{ t: "link", url: "/apps/app/Order?orderId=O7" }]] },
            { cells: [[{ t: "link", url: "/apps/app/Order?orderId=O8" }]] }] }] }] };
        moqui.request = (url) => { pages.push(url); return Promise.resolve({ json: answer }); };
        try {
            assert.equal(keymap.handle(key("]"), 2000), true);
            await new Promise((resolve) => setTimeout(resolve, 0));
            assert.deepEqual(pages, ["/apps/app/Orders?statusId=Open&pageIndex=2&renderMode=tui"]);
            assert.deepEqual(vm.urls, ["/qapps/app/Order?orderId=O6", "/qapps/app/Order/Items?orderId=O7"]);
            assert.deepEqual([vm.recordWalk.list, vm.recordWalk.links, vm.recordWalk.at, vm.recordWalk.offset, vm.recordWalk.page],
                ["/qapps/app/Orders?statusId=Open&pageIndex=2", ["/qapps/app/Order?orderId=O7", "/qapps/app/Order?orderId=O8"], 0, 6, 2]);
            go("/qapps/app/Order/Items", { orderId: "O7", tab: "x" });
            assert.equal(vm.recordWalkText, "7 of 212");
            // the page before, answered as page 2 again: not the page asked for, a message and the walk as it was
            assert.equal(keymap.handle(key("["), 2500), true);
            await new Promise((resolve) => setTimeout(resolve, 0));
            assert.deepEqual(pages[1], "/apps/app/Orders?statusId=Open&pageIndex=1&renderMode=tui");
            assert.deepEqual([vm.urls.length, vm.notes], [2, [vm.labels.recordFirstOfPage]]);
        } finally {
            moqui.request = request;
        }
        // the walk of the first page again, for what follows
        options.methods.onListLinkClick.call(vm, { button: 0, target: at("O6") });
        go("/qapps/app/Order/Items", { orderId: "O6", tab: "x" });
        vm.urls.length = 1;
        vm.notes.length = 0;
        // typed into a field: nothing
        assert.equal(keymap.handle(key("[", { target: input }), 3000), false);
        assert.equal(keymap.handle(key("["), 4000), true);
        assert.deepEqual(vm.urls, ["/qapps/app/Order?orderId=O6", "/qapps/app/Order/Items?orderId=O5"]);
        // back on the list as it was: kept; the list found again: dropped, and a record of it then has no place and no keys
        go("/qapps/app/Orders", { statusId: "Open" });
        assert.ok(vm.recordWalk);
        // the list's own client state in its url (the row peeked, the tree's level) is the list as it was
        go("/qapps/app/Orders", { statusId: "Open", peekId: "O5", treeLevel: "2" });
        assert.ok(vm.recordWalk);
        go("/qapps/app/Orders", { statusId: "Held" });
        assert.equal(vm.recordWalk, null);
        assert.equal(walk.load(), null);
        go("/qapps/app/Order", { orderId: "O5" });
        assert.equal(vm.recordWalkText, "");
        assert.equal(keymap.handle(key("]"), 5000), false);
        // the customer column links two of the three rows: counted among themselves; a filter link and a special row walk nothing
        go("/qapps/app/Orders", { statusId: "Open" });
        vm.currentLinkUrl = "/qapps/app/Orders?statusId=Open";
        const customers = walk.fromLink(at("P2"), vm.currentLinkUrl);
        assert.deepEqual([customers.links, customers.at, customers.offset, customers.total, customers.size],
            [["/qapps/app/Party?partyId=P1", "/qapps/app/Party?partyId=P2"], 1, 0, 2, undefined]);
        assert.equal(walk.otherPage(customers, 1), null, "a walk of fewer links than rows asks for no other page");
        // a palette find's rows to the same screen walk; one of another screen, a more row, or a group of the client's do not
        const found = { key: "source:MarbleRecords", rows: [{ index: 0, url: "/qapps/app/Order?orderId=O1" }, { index: 1, url: "/qapps/app/Party?partyId=P1" },
            { index: 2, url: "/qapps/app/Order?orderId=O2" }, { index: 3, url: "/qapps/app/Search?q=o", more: true }] };
        const byFind = moqui.shellPalette.walkOf([found], { index: 2, url: "/qapps/app/Order?orderId=O2" });
        assert.deepEqual([byFind.links, byFind.at, byFind.total, byFind.list], [["/qapps/app/Order?orderId=O1", "/qapps/app/Order?orderId=O2"], 1, 2, ""]);
        assert.equal(moqui.shellPalette.walkOf([found], found.rows[1]), null);
        assert.equal(moqui.shellPalette.walkOf([Object.assign({}, found, { key: "recent" })], found.rows[0]), null);
        assert.equal(walk.text(customers, 1, vm.labels.recordOf), "2 of 2");
        assert.equal(walk.fromLink(at("filter"), vm.currentLinkUrl), null);
        assert.equal(walk.fromLink(at("F"), vm.currentLinkUrl), null);
        assert.equal(walk.fromLink(at("total"), vm.currentLinkUrl), null);
        assert.equal(walk.target(customers, 1, 1, "/qapps/app/Party"), null);
        // where: another record, or a path that only starts the same, is not in the walk
        const orders = walk.fromLink(at("O4"), vm.currentLinkUrl);
        assert.equal(walk.where(orders, "/qapps/app/Order", { orderId: "O9" }), -1);
        assert.equal(walk.where(orders, "/qapps/app/OrderItems", { orderId: "O4" }), -1);
        // a session the server ended or that expired (a 401's re-login dialog) drops the walk, as a sign-out does
        vm.recordWalk = orders;
        walk.save(orders);
        let asked = 0;
        vm.reLoginShowDialog = () => { asked++; };
        options.methods.reLoginCheckShow.call(vm);
        assert.deepEqual([vm.recordWalk, walk.load(), asked], [null, null, 1]);
        // and moqui.handleAjaxError's 401 drops the tab's walk before it asks for the sign-in again
        walk.save(orders);
        const savedRoot = moqui.webrootVue;
        moqui.webrootVue = { reLoginCheckShow: () => { asked++; }, addNotify() {} };
        const warn = console.warn;
        console.warn = () => {};
        try { moqui.handleAjaxError({ status: 401 }); } finally { moqui.webrootVue = savedRoot; console.warn = warn; }
        assert.deepEqual([walk.load(), asked], [null, 2]);
        // a sign-in the dialog's password or code did not finish: the server's reason is shown and the password asked again
        const shown = [];
        const savedNotify = moqui.notifyMessages;
        moqui.notifyMessages = (messages, errors) => { shown.push(errors); return true; };
        vm.reLoginCheckShow = options.methods.reLoginCheckShow;
        try { options.methods.reLoginRefused.call(vm, { status: 401, json: { errorCode: 401, errors: "Not signed in" } }); }
        finally { moqui.notifyMessages = savedNotify; }
        assert.deepEqual([shown, asked], [["Not signed in"], 3]);
    } finally {
        off();
        walk.save(null);
        host.remove();
    }
});

test("the KEYMAP preference changes a binding's keys by scope and action, else by its keys", () => {
    keymap.scopes.length = 0;
    const ran = [];
    assert.equal(keymap.setOverrides('{"global": {"palette": "Mod+P", "g c": "g x", "help": 4}, "inbox": "no"}'), true);
    assert.deepEqual(keymap.overrides, { global: { palette: "Mod+P", "g c": "g x" } });
    const off = keymap.registerScope("global", [{ keys: "Mod+K", action: "palette", label: "Search", run: () => { ran.push("palette"); } },
        { keys: "g c", label: "Contacts", run: () => { ran.push("contacts"); } }]);
    assert.equal(keymap.handle(key("k", { ctrlKey: true }), 1000), false);
    assert.equal(keymap.handle(key("p", { ctrlKey: true }), 1000), true);
    keymap.handle(key("g"), 2000);
    keymap.handle(key("x"), 2100);
    assert.deepEqual(ran, ["palette", "contacts"]);
    assert.equal(keymap.describe().find((entry) => entry.label === "Contacts").keys, "g x");
    // a value that is not JSON of a map is ignored, and said so
    assert.equal(keymap.setOverrides("{not json"), false);
    assert.deepEqual(keymap.overrides, {});
    assert.equal(keymap.setOverrides("[1]"), false);
    assert.equal(keymap.setOverrides(""), true);
    off();
});

test("the forms of the screen context: forms with their fields, lists with rows and find fields, filters and the selection", () => {
    const form = (name, type, fields, extra) => Object.assign({ $options: { name: type }, $attrs: { name, id: name }, fields }, extra);
    const tables = ["EnumList", "MultiList"];
    const sel = { $options: { name: "mCheckboxSet" }, checkboxValues: ["A", "B", "C"], checkboxStates: [true, false, true],
        getCheckboxValueArray() { return this.checkboxValues.filter((v, i) => this.checkboxStates[i]); } };
    const vms = [
        form("EditEnum", "mForm", { enumId: "A", description: "One", moquiFormName: "EditEnum" }),
        form("EnumList_header", "mFormLink", { description: "", description_op: "contains", enumTypeId: "", pageIndex: "0" }),
        form("EnumList_0", "mForm", { enumId: "A", sequenceNum: "1" }),
        form("EnumList_1", "mForm", { enumId: "B", sequenceNum: "2", moquiSessionToken: "t", moquiPageValues: "statusId=" }),
        form("FindOrders", "mFormLink", { orderId: "", statusId: "" }),
        form("MultiList", "mForm", { enumId_0: "A", enumId_1: "B", sequenceNum_0: "1", _isMulti: "true" }),
        { $options: { name: "mFormList" }, name: "ClientList", rowList: [{ a: 1, b: 2 }, { a: 3 }], selectedRows() { return [this.rowList[1]]; } },
        sel,
        form("", "mForm", { x: "1" })];
    const dom = { hasTable: (name) => tables.indexOf(name) >= 0, holds: (vm, name) => vm === sel && name === "EnumList" };
    const params = { description: "Quasar", description_op: "contains", enumTypeId: "", pageIndex: "2", statusId: "OrderOpen", other: "x" };
    const out = moqui.screenFormsContext(vms, dom, params, "EnumList");
    assert.deepEqual(out.forms, [
        { name: "EditEnum", kind: "form", fields: ["enumId", "description"] },
        { name: "EnumList", kind: "list", fields: ["enumId", "sequenceNum"], findFields: ["description", "description_op", "enumTypeId"], rows: 2 },
        { name: "FindOrders", kind: "find", fields: ["orderId", "statusId"] },
        { name: "MultiList", kind: "list", fields: ["enumId", "sequenceNum"], rows: 2 },
        { name: "ClientList", kind: "list", fields: ["a", "b"], rows: 2 }]);
    assert.deepEqual(out.filters, [{ form: "EnumList", parameters: { description: "Quasar", description_op: "contains" } },
        { form: "FindOrders", parameters: { statusId: "OrderOpen" } }]);
    assert.deepEqual(out.selection, { form: "EnumList", ids: ["A", "C"] });
    // a client list's selection is its rows; no selection form, no selection; no find parameters, no filters
    assert.deepEqual(moqui.screenFormsContext(vms, dom, {}, "ClientList").selection, { form: "ClientList", ids: [], rows: [{ a: 3 }] });
    const none = moqui.screenFormsContext(vms, dom, {}, "");
    assert.equal(none.selection, null);
    assert.equal(none.filters, null);
    assert.deepEqual(moqui.screenFormsContext([], null, {}, ""), { forms: [], filters: null, selection: null });
});

// The root's options as a plain object, with its computed properties as getters over it.
test("only a signed-in desktop shell can configure printers and a host error is shown", async () => {
    const previous = window.moquiDesktop, messages = [];
    try {
        delete window.moquiDesktop;
        assert.equal(makeRoot({userId: "sample"}).desktopPrinting, "");
        window.moquiDesktop = { printing: { configure: async () => { throw new Error("Printer unavailable"); } } };
        assert.equal(makeRoot({}).desktopPrinting, "");
        const vm = makeRoot({userId: "sample"}, { $q: { notify: (msg) => messages.push(msg) } });
        assert.ok(vm.desktopPrinting);
        await vm.configurePrinters();
        assert.deepEqual(messages, [{type: "negative", message: "Printer unavailable"}]);
    } finally { window.moquiDesktop = previous; }
});

const makeRoot = (config, extra) => {
    const options = qvt.rootOptions(Object.assign({ basePath: "/apps", linkBasePath: "/qapps", appRootPath: "" }, config));
    const vm = Object.assign(options.data(), { currentPath: "/apps/Hub/Contacts", currentParameters: {} }, extra);
    vm.labels = Object.assign({}, qvt.shellLabels, vm.labels);
    Object.keys(options.methods).forEach((name) => { vm[name] = options.methods[name].bind(vm); });
    Object.keys(options.computed).forEach((name) => {
        const computed = options.computed[name];
        if (name === "currentPath") return;
        Object.defineProperty(vm, name, { get: () => (typeof computed === "function" ? computed : computed.get).call(vm), configurable: true });
    });
    return vm;
};

test("mounting a cold shell keeps one history entry and replaces the start-app root", () => {
    const originalUrl = location.href;
    const fixture = document.createElement("div");
    fixture.id = "apps-root";
    document.body.appendChild(fixture);
    try {
        for (const [path, expected] of [
            ["/qapps/Products/Settings/Index?owner=example#policy", "/qapps/Products/Settings/Index?owner=example#policy"],
            ["/qapps?owner=example", "/qapps/Hub?owner=example"]
        ]) {
            history.replaceState({fixture: true}, "", path);
            const before = history.length, visits = [];
            const config = {basePath: "/apps", linkBasePath: "/qapps", appRootPath: "", startApp: "Hub"};
            const options = qvt.rootOptions(config), vm = makeRoot(config);
            vm.setUrl = (url, body, done, push = true) => {
                visits.push({url, push});
                if (push) history.pushState(null, "", url);
            };
            vm.loadShellData = () => {};
            vm.shellKeyBindings = () => [];
            Object.defineProperty(vm, "pushOn", {value: false});
            try {
                options.mounted.call(vm);
                assert.equal(history.length, before, "the document navigation already created this entry");
                assert.equal(location.pathname + location.search + location.hash, expected);
                assert.deepEqual(history.state, {fixture: true}, "startup preserves the existing history state");
                assert.deepEqual(visits, [{url: expected.split("#")[0], push: false}]);
            } finally {
                options.unmounted.call(vm);
            }
        }
    } finally {
        history.replaceState(null, "", originalUrl);
        fixture.remove();
    }
});

test("a quick-create kind whose screen a palette action already names is offered once in the palette, as the action", () => {
    const vm = makeRoot({}, { currentPathList: ["Hub", "Home"] });
    vm.shellData = { apps: [{ name: "Hub", title: "Hub", path: "/qapps/Hub", menu: [], providers: {
        quickCreate: [{ kind: "invite", label: "Invite users", url: "/qapps/Hub/Invite", requiresRecord: false },
            { kind: "note", label: "Note", url: "/qapps/Hub/QuickNote", requiresRecord: false }],
        paletteActions: [{ label: "Invite users", url: "/qapps/Hub/Invite" }] } }], shell: {}, counts: {} };
    assert.deepEqual(vm.paletteActions.map((action) => [action.title, action.url || null]), [["Invite users", "/qapps/Hub/Invite"],
        ["Create: Note", null]]);
});

test("the header's buttons: Today, Alerts, a divider, Chat, Call, and one for mail and messages with the two counts added up", () => {
    const all = { trayToday: "/qapps/Hub/Today", trayChat: "/qapps/Comms/Chat", trayNotifications: "/qapps/Hub/Alerts", trayDialer: "/qapps/Comms/Dialer",
        mailScreen: "/qapps/Comms/Inbox", messagesScreen: "/qapps/Comms/Inbox?view=internal", callsScreen: "/qapps/Comms/Calls/History?outcome=missed" };
    const vm = makeRoot({ linkBasePath: "/qapps", basePath: "/apps" });
    const shown = (theme) => { vm.shellData = { apps: [], shell: Object.assign({}, all, theme), counts: {} }; return vm.headerCounters; };
    const brief = (list) => list.map((counter) => (counter.dividerBefore ? "| " : "") + counter.key + (counter.tray ? "" : " " + counter.url));
    vm.shellCounts = { today: 1, notifications: 2, chat: 4, email: 3, messages: 2, calls: 1 };
    assert.deepEqual(brief(shown()), ["today", "notifications", "| chat", "dialer", "mail /qapps/Comms/Inbox"]);
    // the drawer's tabs are in the same order, with the same names, icons and counts
    assert.deepEqual(vm.trayTabs.map((tab) => tab.key), ["today", "notifications", "chat", "dialer"]);
    assert.deepEqual(vm.trayTabs.map((tab) => [tab.label, tab.icon]), [["Today", "sym_o_today"], ["Alerts", "sym_o_notifications"], ["Chat", "sym_o_chat"], ["Call", "sym_o_call"]]);
    assert.deepEqual(vm.headerCounters.slice(0, 4).map((counter) => vm.counterText(counter)), vm.trayTabs.map((tab) => vm.countText(tab.key)));
    assert.deepEqual(vm.headerCounters.map((counter) => counter.label), ["Today", "Alerts", "Chat", "Call, Missed calls: 1", "Mail: 3, Messages: 2"]);
    assert.equal(vm.counterText(vm.headerCounters[4]), "5");
    // the counts of a later push, and none
    vm.onShellNotification({ topic: "shellCounts", message: { email: { total: 120 }, messages: 1 } });
    assert.equal(vm.counterText(vm.headerCounters[4]), "99+");
    assert.equal(vm.headerCounters[4].label, "Mail: 99+, Messages: 1");
    vm.shellCounts = {};
    assert.deepEqual(vm.headerCounters.slice(3).map((counter) => [counter.label, vm.counterCount(counter)]), [["Call", 0], ["Mail, Messages", 0]]);
    // a user who may see one of the two gets that one's screen, name and count
    vm.shellCounts = { email: 3, messages: 2, calls: 5 };
    const last = (theme) => { const counter = shown(theme).slice(-1)[0]; return [counter.key, counter.label, counter.url, vm.counterCount(counter)]; };
    assert.deepEqual(last({ messagesScreen: null }), ["email", "Mail", "/qapps/Comms/Inbox", 3]);
    assert.deepEqual(last({ mailScreen: null }), ["messages", "Messages", "/qapps/Comms/Inbox?view=internal", 2]);
    // Call with no screen of the missed calls counts none; missed calls with no Call tab are a link to them
    assert.deepEqual(last({ mailScreen: null, messagesScreen: null, callsScreen: null }), ["dialer", "Call", undefined, 0]);
    assert.deepEqual(last({ mailScreen: null, messagesScreen: null, trayDialer: null }), ["calls", "Missed calls", all.callsScreen, 5]);
    // the divider is only between two groups
    assert.deepEqual(brief(shown({ trayToday: null, trayNotifications: null, messagesScreen: null })), ["chat", "dialer", "email /qapps/Comms/Inbox"]);
    // on a phone the tray's buttons are one, and Call is there while there are missed calls; its tab links to them, closing the
    // drawer, which covers the page there
    vm.$q = { screen: { width: 390, lt: { sm: true } } };
    assert.deepEqual(brief(shown()), ["tray", "| dialer", "mail /qapps/Comms/Inbox"]);
    assert.equal(vm.headerCounters[0].label, "Today, Alerts, Chat");
    assert.deepEqual(vm.missedCalls, { url: all.callsScreen, count: "5" });
    const went = [];
    vm.setUrl = (url) => went.push(url);
    vm.toggleTray("dialer");
    assert.deepEqual([vm.trayOpen, vm.trayTab], [true, "dialer"]);
    vm.openMissedCalls();
    assert.deepEqual([went, vm.trayOpen], [[all.callsScreen], false]);
    vm.shellCounts = {};
    assert.deepEqual(brief(vm.headerCounters), ["tray", "| mail /qapps/Comms/Inbox"]);
    assert.equal(vm.missedCalls, null);
    // where Call is the drawer's only tab no other button opens it, so it stays
    assert.deepEqual(brief(shown({ trayToday: null, trayNotifications: null, trayChat: null })), ["dialer", "mail /qapps/Comms/Inbox"]);
});

test("beside a web tab of the desktop app a count opens its tab of the drawer or its screen, and the whole window has its page and drawer back", () => {
    const all = { trayToday: "/qapps/Hub/Today", trayChat: "/qapps/Comms/Chat", trayNotifications: "/qapps/Hub/Alerts", trayDialer: "/qapps/Comms/Dialer",
        mailScreen: "/qapps/Comms/Inbox", messagesScreen: "/qapps/Comms/Inbox?view=internal", callsScreen: "/qapps/Comms/Calls/History?outcome=missed" };
    const vm = makeRoot({ linkBasePath: "/qapps", basePath: "/apps" }, { currentPathList: ["Hub", "Contacts"], $q: { screen: { width: 400, lt: { sm: true } } } });
    const theme = (change) => { vm.shellData = { apps: [], shell: Object.assign({}, all, change), counts: {} }; };
    const went = [];
    vm.setUrl = (url) => went.push(url);
    const press = (tab) => vm.onBrowse({ detail: { column: true, tab } });
    const column = (on) => vm.onBrowse({ detail: { column: on } });
    theme();
    vm.shellCounts = { today: 1, calls: 2, email: 3, messages: 1 };
    // the tab of a count is the one of its key, or the one that shows it
    column(true);
    assert.deepEqual([vm.trayOpen, vm.trayTab], [true, "today"]);
    assert.deepEqual(["chat", "calls", "updates", "overdue", "approvals", "today"].map((key) => { press(key); return vm.trayTab; }),
        ["chat", "dialer", "notifications", "today", "notifications", "today"]);
    column(false);
    assert.deepEqual([vm.trayOpen, went], [false, []]);
    // mail and messages have no tab: the screen of their button, with the drawer that would cover it shut
    column(true);
    press("mail");
    assert.deepEqual([went, vm.trayOpen], [[all.mailScreen], false]);
    column(false);
    assert.deepEqual([went.slice(1), vm.trayOpen], [["/qapps/Hub/Contacts"], false]);
    // the drawer the user had open is open again, and the page is the one before the first press
    vm.openTray("chat");
    column(true);
    press("mail");
    vm.currentPathList = ["Comms", "Inbox"];
    press("messages");
    press("today");
    column(false);
    assert.deepEqual([went.slice(-1), vm.trayOpen, vm.trayTab], [["/qapps/Hub/Contacts"], true, "chat"]);
    // once
    const before = went.length;
    column(true);
    column(false);
    assert.deepEqual([went.length, vm.trayOpen], [before, true]);
    vm.closeTray();
    // the missed calls without a Call tab: their screen, as the header's button
    theme({ trayDialer: null });
    press("calls");
    assert.deepEqual([went.slice(-1), vm.trayOpen], [[all.callsScreen], false]);
});

test("the shell is that of the suite of the app in the page, and an app of none keeps the suite the person came from", () => {
    const kept = [moqui.pageSuite, sessionStorage.getItem("moqui.suite"), localStorage.getItem("moqui.suite")];
    sessionStorage.removeItem("moqui.suite");
    localStorage.removeItem("moqui.suite");
    const watch = qvt.rootOptions({}).watch;
    const app = (name, suite, extra) => ({ name, title: name, suite, path: "/qapps/" + name, menu: [], providers: Object.assign({
        quickCreate: [{ kind: name, label: name, url: "/qapps/" + name + "/New" }],
        accountMenuItems: [{ label: name, url: "/qapps/" + name + "/Settings" }], notificationTopics: [name + "Due"],
        keymaps: [{ scope: "global", keys: [{ keys: "g x", label: "To " + name, url: "/qapps/" + name }] }],
        paletteSources: [{ group: "Records", label: name }], paletteActions: [{ label: "Find in " + name, url: "/qapps/" + name + "/Find" }] }, extra) });
    const data = { apps: [app("Work", "business"), app("House", "home"), app("Maps", null)], counts: { today: 3 },
        shell: { trayToday: "/qapps/Work/Today", trayChat: "/qapps/Work/Chat", mailScreen: "/qapps/Work/Mail" },
        suites: { home: { shell: { trayToday: "/qapps/House/Today", trayChat: null, mailScreen: null }, counts: { today: 1 } } } };
    try {
        const vm = makeRoot({}, { currentPathList: ["Maps"] });
        const visits = [];
        vm.setUrl = (url) => visits.push(url);
        vm.loadShellIndicators = () => {};
        vm.shellData = data;
        vm.takeCounts(data.counts, { home: data.suites.home.counts });
        // as the page's watchers do when its app changes
        const go = (name) => {
            const before = [vm.pageSuite, vm.shellSuite];
            vm.currentPathList = [name];
            if (vm.pageSuite !== before[0]) watch.pageSuite.handler.call(vm, vm.pageSuite, before[0]);
            if (vm.shellSuite !== before[1]) watch.shellSuite.call(vm, vm.shellSuite, before[1]);
        };
        const shown = () => ({ suite: vm.pageSuite, tray: vm.trayTabs.map((tab) => tab.url).join(), buttons: vm.headerCounters.length, today: vm.countOf("today"),
            create: vm.quickCreateItems.map((item) => item.kind).join(), menu: vm.accountMenuItems.map((item) => item.label).join(),
            sources: vm.paletteSources.map((source) => source.label).join(), screens: vm.shellNotificationTopics.join() });
        // no app has said a suite yet: everything, with the theme's shell
        assert.deepEqual(shown(), { suite: "", tray: "/qapps/Work/Today,/qapps/Work/Chat", buttons: 3, today: 3, create: "Maps,Work,House",
            menu: "Maps,Work,House", sources: "Work", screens: "WorkDue,HouseDue,MapsDue" });
        go("House");
        const house = { suite: "home", tray: "/qapps/House/Today", buttons: 1, today: 1, create: "House,Maps", menu: "House,Maps", sources: "House", screens: "HouseDue,MapsDue" };
        assert.deepEqual(shown(), house);
        assert.deepEqual(moqui.suiteHeaders(), { [moqui.PAGE_SUITE]: "home" });
        // one go-to key of two suites leads into the page's
        vm.registerProviderKeys();
        const press = () => {
            ["g", "x"].forEach((key) => moqui.keymap.handle({ key, target: document.body, preventDefault() {} }));
            return visits.pop();
        };
        assert.equal(press(), "/qapps/House");
        go("Maps");
        assert.deepEqual(shown(), Object.assign({}, house, { create: "Maps,House", menu: "Maps,House" }));
        // a push has the counts of both, and one of an older server the theme's alone
        vm.onShellNotification({ topic: "shellCounts", message: { today: 5, suites: { home: { today: 2 } } } });
        assert.equal(vm.countOf("today"), 2);
        vm.onShellNotification({ topic: "shellCounts", message: { today: 6 } });
        assert.equal(vm.countOf("today"), 2);
        // a count that a push cannot tell stays, and the page asks for its own; another suite's asks for nothing
        const { loadShellCounts } = vm;
        let asked = 0;
        vm.loadShellCounts = () => { asked++; };
        vm.onShellNotification({ topic: "shellCounts", message: { today: 6, suites: { home: { byPage: ["today"], chat: 4 }, other: { byPage: ["today"] } } } });
        assert.deepEqual([vm.countOf("today"), vm.countOf("chat"), asked], [2, 4, 1]);
        vm.onShellNotification({ topic: "shellCounts", message: { today: 6, suites: { home: { today: 2 }, other: { byPage: ["today"] } } } });
        assert.equal(asked, 1);
        // one that failed is taken as it is, and is not asked for again
        vm.onShellNotification({ topic: "shellCounts", message: { today: 6, suites: { home: { today: 2, chat: null } } } });
        assert.deepEqual([vm.countOf("today"), vm.countOf("chat"), asked], [2, 0, 1]);
        vm.loadShellCounts = loadShellCounts;
        vm.recentRecords = [{ app: "Work", title: "Order" }, { app: "House", title: "Chore" }, { app: "Maps", title: "Place" }];
        vm.navHistoryList = [];
        assert.deepEqual(vm.paletteRecent.map((row) => row.title), ["Chore", "Place"]);
        // the screens of this page in place of records are the suite's too
        vm.recentRecords = [];
        vm.navHistoryList = [["Here", "Maps"], ["Orders", "Work/Orders?a=1"], ["Chores", "House/Chores?a=1"], ["Places", "Maps"], ["All apps", ""]]
            .map(([title, path]) => ({ title, pathWithParams: "/qapps" + (path && "/" + path) }));
        assert.deepEqual(vm.paletteRecent.map((row) => row.title), ["Chores", "Places", "All apps"]);
        vm.recentRecords = [{ app: "House", title: "Chore" }];
        vm.recentRecordsAt = Date.now();
        go("Work");
        assert.deepEqual([vm.pageSuite, vm.countOf("today"), vm.trayTabs.length], ["business", 6, 2]);
        assert.deepEqual([vm.recentRecords, vm.recentRecordsAt], [null, 0], "asked anew, as the server lists the suite's alone");
        assert.equal(press(), "/qapps/Work");
        go("Maps");
        assert.deepEqual([vm.pageSuite, vm.paletteSources[0].label], ["business", "Work"]);
        // a new tab begins in the suite of the last, but for who has no app of it
        assert.equal(moqui.keptSuite(), "business");
        const other = makeRoot({}, { currentPathList: ["Maps"] });
        other.shellData = Object.assign({}, data, { apps: data.apps.slice(1) });
        assert.deepEqual([other.lastSuite, other.pageSuite], ["business", "home"], "their only suite");
        vm.providerKeysOff.forEach((off) => off());
    } finally {
        moqui.pageSuite = kept[0];
        [sessionStorage, localStorage].forEach((storage, index) => {
            if (kept[index + 1]) storage.setItem("moqui.suite", kept[index + 1]); else storage.removeItem("moqui.suite");
        });
    }
});

test("a tab keeps the suite it was opened in, and the shell data is asked for what the page was opened for", async () => {
    const kept = [moqui.pageSuite, sessionStorage.getItem("moqui.suite"), localStorage.getItem("moqui.suite")];
    const { request, pageParameters, pageParameterNames } = moqui;
    const asked = [];
    const home = { name: "House", title: "House", suite: "home", path: "/qapps/House", menu: [], providers: {}, pageParameters: ["placeId"], followsPage: true };
    let data = { apps: [home, { name: "Work", title: "Work", suite: "business", path: "/qapps/Work", menu: [], providers: {} }], shell: {}, counts: null, suites: {} };
    moqui.request = (url, options) => { asked.push([url, options.pageParameters]); return Promise.resolve({ json: data }); };
    moqui.pageParameters = {};
    moqui.pageParameterNames = {};
    sessionStorage.removeItem("moqui.suite");
    localStorage.setItem("moqui.suite", "home");
    try {
        const vm = makeRoot({}, { currentPathList: ["House"], currentParameters: { placeId: "P1", note: "x".repeat(200) } });
        ["registerProviderKeys", "restoreTray", "loadShellIndicators", "renewRecentRecords", "rememberHistory"].forEach((name) => { vm[name] = () => {}; });
        const loaded = vm.loadShellData();
        // the first answer about the page comes in between: the same place
        vm.keepPageParameters({ placeId: "P1" });
        await loaded;
        assert.deepEqual(asked, [["/shellData", { placeId: "P1" }]]);
        // another tab goes on in the other suite
        localStorage.setItem("moqui.suite", "business");
        assert.deepEqual([vm.pageSuite, moqui.keptSuite()], ["home", "home"]);
        // the page has another place since: what follows it is asked again, once
        vm.keepPageParameters({ placeId: "P2" });
        vm.keepPageParameters({ placeId: "P2" });
        await new Promise((done) => setTimeout(done, 0));
        assert.deepEqual(asked.slice(1), [["/shellData", { placeId: "P2" }]]);
        // nothing follows it: nothing asked
        data = Object.assign({}, data, { apps: [Object.assign({}, home, { followsPage: undefined })] });
        await vm.loadShellData();
        vm.keepPageParameters({ placeId: "P3" });
        assert.equal(asked.length, 3);
    } finally {
        Object.assign(moqui, { request, pageParameters, pageParameterNames, pageSuite: kept[0] });
        [sessionStorage, localStorage].forEach((storage, index) => {
            if (kept[index + 1]) storage.setItem("moqui.suite", kept[index + 1]); else storage.removeItem("moqui.suite");
        });
        history.replaceState(history.state, "", location.pathname);
    }
});

test("the header names the suite of the app beside its title for who has apps of several, and no other app's", () => {
    const app = (name, suite) => ({ name, title: name === "HomeCommons" ? "Commons" : name, suite, path: "/qapps/" + name, menu: [], providers: {} });
    const vm = makeRoot({}, { currentPathList: ["HomeCommons"] });
    vm.navMenuList = [{ name: "apps", title: "Applications" }, { name: "HomeCommons", title: "Commons", group: "Home" }];
    assert.equal(vm.headerSuite, "", "no shell data yet");
    const both = { apps: [app("HomeCommons", "home"), app("Commons", "business"), app("Maps", null)], shell: {}, counts: null };
    vm.shellData = both;
    assert.deepEqual([vm.headerTitle, vm.headerSuite], ["Commons", "Home"]);
    vm.currentPathList = ["Commons"];
    assert.equal(vm.headerSuite, "", "the menu data is still of the app left");
    vm.navMenuList = [vm.navMenuList[0], { name: "Commons", title: "Commons", group: "Business" }];
    assert.equal(vm.headerSuite, "Business");
    vm.shellData = Object.assign({}, both, { apps: both.apps.slice(1) });
    assert.equal(vm.headerSuite, "", "apps of one suite, and of none");
    vm.shellData = both;
    vm.currentPathList = ["Maps"];
    vm.navMenuList = [vm.navMenuList[0], { name: "Maps", title: "Maps", group: "Server" }];
    assert.equal(vm.headerSuite, "", "an app of no suite");
    vm.currentPathList = ["AppList"];
    assert.equal(vm.headerSuite, "");
});

test("the root's shell: the current app and its title, the + menu, the account menu, the tray tabs and the header counters", () => {
    const vm = makeRoot({ shell: { title: "Theme title" } }, { currentPathList: ["gallery", "Detail"] });
    assert.equal(vm.headerTitle, "Theme title", "no shell data yet");
    assert.deepEqual(vm.quickCreateItems, []);
    assert.deepEqual(vm.trayTabs, []);
    assert.deepEqual(vm.headerCounters, []);
    vm.shellData = { apps, shell: { trayToday: "/qapps/Hub/Panel/Today", trayChat: null, trayNotifications: "/qapps/Hub/Panel/Notifications",
        mailScreen: "/qapps/Mail/Inbox", messagesScreen: "/qapps/Mail/Messages", quickCreate: "/qapps/Hub/QuickCreate" },
        counts: { today: 3, email: { total: 120 }, messages: 2, notifications: 0, updates: 7 } };
    vm.shellCounts = vm.shellData.counts;
    assert.equal(vm.currentApp.name, "gallery");
    assert.equal(vm.headerTitle, "Gallery");
    // the breadcrumbs start below the app root, whose title the header shows; outside an app, below the apps root
    assert.equal(vm.breadcrumbStart, 2);
    // the title's menu is that app-root entry: its subscreens are the top-level screens. A tab menu, and the AppList, have none.
    vm.navMenuList = [
        { name: "apps", title: "Applications", subscreens: [{ name: "gallery", title: "Gallery" }] },
        { name: "gallery", title: "Gallery", subscreens: [
            { name: "Widgets", title: "Widgets", pathWithParams: "/apps/gallery/Widgets" },
            { name: "Detail", title: "Detail", pathWithParams: "/apps/gallery/Detail", active: true }] }];
    assert.equal(vm.appScreenMenu.name, "gallery");
    assert.deepEqual(vm.appScreenMenu.subscreens.map((item) => item.name), ["Widgets", "Detail"]);
    vm.navMenuList[1].hasTabMenu = true;
    assert.equal(vm.appScreenMenu, null);
    vm.currentPathList = ["AppList"];
    assert.equal(vm.breadcrumbStart, 1);
    assert.equal(vm.appScreenMenu, null);
    vm.currentPathList = ["gallery", "Detail"];
    vm.navMenuList[1].hasTabMenu = false;
    // the current app's kinds first; a kind that needs a record only with one in context
    assert.deepEqual(vm.quickCreateItems.map((item) => item.label), ["Gallery note", "Task"]);
    assert.deepEqual(vm.currentAppQuickCreate.map((item) => item.label), ["Gallery note"]);
    vm.screenContexts.push({ key: "c1", value: { recordEntity: "moqui.basic.Enumeration", recordId: "STT_INTERNAL", title: "Internal" } });
    assert.deepEqual(vm.quickCreateItems.map((item) => item.label), ["Gallery note", "Task", "Activity"]);
    assert.deepEqual(vm.accountMenuItems.map((item) => item.label), ["Preferences again"]);
    // and the page of what one's own pages report, while the server offers a choice
    vm.reportsUrl = "/qapps/ReportsOfUse";
    assert.deepEqual(vm.accountMenuItems.map((item) => item.label), ["Preferences again", "Reports of errors and use"]);
    vm.reportsUrl = "";
    // and a link of its own to the account of somebody from outside, on their site: no screen of this server
    const site = "https://club.example.test/account/Settings";
    assert.deepEqual([vm.accountUrl, makeRoot({ accountUrl: site }).accountUrl], ["", site]);
    assert.match(qvt.components["m-qapps-root"].template, /<q-item v-if="accountUrl" id="m-account-site" tag="a" :href="accountUrl" target="_blank" rel="noopener"/);
    assert.deepEqual(vm.paletteSources.map((source) => source.group), ["Records", "People", "GalleryEnumerations"]);
    // the palette's actions, then the + menu's kinds as Create (Big-Reviews1 6.3, A1-2), each opening its quick-create dialog
    assert.deepEqual(vm.paletteActions.map((action) => action.title), ["Open the widget gallery", "New event", "Create: Gallery note",
        "Create: Task", "Create: Activity"]);
    assert.deepEqual(vm.paletteActions.slice(2).map((action) => action.subtitle), ["Gallery", "Hub", "Hub"]);
    vm.paletteActions[3].run();
    assert.equal(vm.quickCreateShow, true);
    assert.equal(vm.quickCreateTitle, "Task");
    vm.quickCreateShow = false;
    // the tray: a tab for each screen the theme names, loaded from /apps; the counters in the header's order
    assert.deepEqual(vm.trayTabs.map((tab) => [tab.key, tab.loadUrl]), [["today", "/apps/Hub/Panel/Today"], ["notifications", "/apps/Hub/Panel/Notifications"]]);
    // Today and Alerts, a divider, then Mail with Messages (Chat and Call are not in this theme)
    assert.deepEqual(vm.headerCounters.map((counter) => [counter.key, counter.tray, counter.url || null, !!counter.dividerBefore]), [["today", true, null, false],
        ["notifications", true, null, false], ["mail", false, "/qapps/Mail/Inbox", true]]);
    // one name for one thing: the header button has its tray tab's
    assert.deepEqual(vm.trayTabs.map((tab) => tab.label), ["Today", "Alerts"]);
    assert.deepEqual(vm.headerCounters.slice(0, 2).map((counter) => counter.label), ["Today", "Alerts"]);
    assert.equal(vm.countOf("today"), 3);
    assert.equal(vm.countText("email"), "99+");
    assert.deepEqual(vm.headerCounters.map((counter) => vm.counterText(counter)), ["3", "0", "99+"]);
    assert.equal(vm.countOf("notifications"), 0);
    assert.equal(vm.countOf("chat"), 0);
    // below 800 px the tray tabs are one tray button with their counts summed; the updates have no button
    vm.$q = { screen: { lt: { sm: true } } };
    vm.shellCounts = { email: 3, messages: 2, today: 1, notifications: 4 };
    assert.deepEqual(vm.headerCounters.map((counter) => counter.key), ["tray", "mail"]);
    assert.deepEqual(vm.headerCounters[0].counts, ["today", "notifications"]);
    assert.equal(vm.headerCounters[0].label, "Today, Alerts");
    assert.equal(vm.headerCounters[0].icon, "sym_o_notifications");
    assert.equal(vm.counterText(vm.headerCounters[0]), "5");
    assert.equal(vm.counterText(vm.headerCounters[1]), "5");
    // the missed calls (the calls count) without a Call tab: a link to the theme's calls screen; below 600 px only while there are some
    vm.shellData.shell.callsScreen = "/qapps/Comms/Calls/History?outcome=missed";
    vm.$q = { screen: { width: 700, lt: { sm: false } } };
    assert.deepEqual(vm.headerCounters.map((counter) => counter.key), ["tray", "calls", "mail"], "a narrow toolbar keeps Calls");
    vm.$q = { screen: { lt: { sm: true } } };
    assert.deepEqual(vm.headerCounters.map((counter) => counter.key), ["tray", "mail"], "no missed calls: no button on a phone");
    vm.shellCounts = Object.assign({}, vm.shellCounts, { calls: 2 });
    assert.deepEqual(vm.headerCounters.map((counter) => counter.key), ["tray", "calls", "mail"]);
    assert.equal(vm.headerCounters[1].url, "/qapps/Comms/Calls/History?outcome=missed");
    assert.equal(vm.counterText(vm.headerCounters[1]), "2");
    vm.$q = { screen: { lt: { sm: false } } };
    vm.shellCounts = Object.assign({}, vm.shellCounts, { calls: 0 });
    assert.deepEqual(vm.headerCounters.map((counter) => counter.key), ["today", "notifications", "calls", "mail"], "always on a wide screen");
    vm.$q = { screen: { lt: { sm: true } } };
    vm.shellData.shell.callsScreen = null;
    vm.shellCounts = { email: 3, messages: 2, today: 1, notifications: 4 };
    // the tray button opens the tray on its last tab, else the first, and closes it
    vm.toggleTray(null);
    assert.equal(vm.trayOpen, true);
    assert.equal(vm.trayTab, "today");
    vm.toggleTray(null);
    assert.equal(vm.trayOpen, false);
    vm.trayTab = "notifications";
    vm.toggleTray(null);
    assert.equal(vm.trayTab, "notifications");
    vm.closeTray();
    vm.trayTab = null;
    vm.trayLoaded = {};
    // one tray tab alone keeps its own button
    const trayChat = vm.shellData.shell.trayToday;
    vm.shellData.shell.trayToday = null;
    assert.deepEqual(vm.headerCounters.map((counter) => counter.key), ["notifications", "mail"]);
    vm.shellData.shell.trayToday = trayChat;
    delete vm.$q;
    vm.shellCounts = vm.shellData.counts;
    // the tray opens on a tab it has, keeps it loaded, and closes; Esc closes it when no dialog or menu is open
    vm.openTray("chat");
    assert.equal(vm.trayOpen, false);
    vm.openTray("today");
    assert.equal(vm.trayOpen, true);
    assert.equal(vm.trayLoaded.today, true);
    assert.deepEqual(vm.assistReach, ["m-canvas", "m-tray"]);
    vm.toggleTray("notifications");
    assert.equal(vm.trayTab, "notifications");
    assert.equal(vm.closeTopmost(), true);
    assert.equal(vm.trayOpen, false);
    assert.equal(vm.closeTopmost(), false);
    assert.equal(vm.trayLoaded.today, true, "a tab stays loaded");
});

test("the root's shell: the notification topics set the counts and reload their tab, and quick create gets the record", () => {
    const vm = makeRoot({}, { currentPathList: ["Hub", "Contacts"] });
    vm.shellData = { apps, shell: { trayToday: "/qapps/Hub/Panel/Today", trayChat: "/qapps/Mail/Panel/Chat", trayNotifications: "/qapps/Hub/Panel/Notifications" }, counts: {} };
    const reloaded = [];
    vm.shellTray = { reload: (key) => reloaded.push(key) };
    ["today", "chat", "notifications"].forEach((tab) => { vm.trayLoaded[tab] = true; });
    vm.trayOpen = true;
    vm.trayTab = "chat";
    vm.onShellNotification({ topic: "shellCounts", message: { today: 2, chat: 1 } });
    assert.deepEqual(vm.shellCounts, { today: 2, chat: 1 });
    vm.onShellNotification({ topic: "shellCounts", message: '{"today": 5}' });
    assert.equal(vm.countOf("today"), 5);
    vm.onShellNotification({ topic: "todayItems" });
    vm.onShellNotification({ topic: "chatRoom:R100" });
    vm.onShellNotification({ topic: "notifications" });
    vm.onShellNotification({ topic: "ChatterMention" });
    vm.onShellNotification({ topic: "SomethingElse" });
    vm.onShellNotification(null);
    assert.deepEqual(reloaded, ["chat", "chat", "today", "chat", "notifications", "notifications"]);
    // a tab not loaded yet is not reloaded
    vm.trayLoaded.today = false;
    vm.onShellNotification({ topic: "todayItems" });
    assert.equal(reloaded.length, 6);

    // quick create: the kind's screen from /apps with the record of the screen context
    vm.screenContexts.push({ key: "c1", value: { recordEntity: "moqui.test.Party", recordId: "EX_JOHN_DOE", title: "John & Co" } });
    vm.openQuickCreate(vm.quickCreateItems.find((item) => item.kind === "task"));
    assert.equal(vm.quickCreateShow, true);
    assert.equal(vm.quickCreateTitle, "Task");
    assert.equal(vm.quickCreateUrl, "/apps/Hub/QuickCreate?kind=task&recordEntity=moqui.test.Party&recordId=EX_JOHN_DOE&recordTitle=John%20%26%20Co");
    assert.deepEqual(vm.assistReach, ["m-canvas", "m-quick-create"]);
    vm.screenContexts.length = 0;
    vm.openQuickCreate({ label: "Gallery note", url: "/qapps/gallery/QuickNote" });
    assert.equal(vm.quickCreateUrl, "/apps/gallery/QuickNote");
    assert.equal(vm.shellLoadPath("/qapps"), "/apps");
    assert.equal(vm.shellLoadPath("/qappsx/y"), "/qappsx/y");
    // the provider keys: a global scope everywhere, an app's scope only in that app
    keymap.scopes.length = 0;
    vm.setUrl = (url) => { vm.wentTo = url; };
    vm.registerProviderKeys();
    assert.deepEqual(keymap.active().map((entry) => entry.keys), ["g c"]);
    vm.currentPathList = ["gallery"];
    assert.deepEqual(keymap.active().map((entry) => entry.keys), ["g w", "g c"]);
    keymap.handle(key("g"), 1000);
    keymap.handle(key("w"), 1100);
    assert.equal(vm.wentTo, "/qapps/gallery/Widgets");
    vm.registerProviderKeys();
    assert.equal(keymap.scopes.length, 2, "registered again, not twice");
    keymap.scopes.length = 0;
});

test("a form in the quick-create dialog closes it when it submits without errors; its own submit-hide-id comes first", () => {
    const comp = qvt.components["m-form"];
    assert.deepEqual(comp.inject.mSubmitHide, { default: null });
    assert.deepEqual(qvt.components["m-shell-quick-create"].provide.call({ me: 1 }), { mSubmitHide: { me: 1 } });
    const hidden = [];
    const emitted = [];
    const make = (extra) => Object.assign({ $root: { setUrl() {}, hideContainer: (id) => hidden.push("container " + id), reloadContainer() {} },
        staysAfter: comp.methods.staysAfter, submitHideId: null, submitReloadId: null, submitMessage: "Saved", mSubmitHide: { hide: () => hidden.push("dialog") }, fields: {}, focusRefused() {},
        $emit: (name, value) => emitted.push([name, value]) }, extra);
    comp.methods.handleResponse.call(make(), { messageInfos: [] });
    comp.methods.handleResponse.call(make(), { errors: ["no"] });
    comp.methods.handleResponse.call(make(), { validationErrors: [{ field: "x", message: "bad" }] });
    comp.methods.handleResponse.call(make({ submitHideId: "MyDialog" }), {});
    comp.methods.handleResponse.call(make({ mSubmitHide: null }), {});
    assert.deepEqual(hidden, ["dialog", "container MyDialog"]);
    // submitted: once for each answer without errors, with the answer
    assert.deepEqual(comp.emits, ["submitted"]);
    assert.deepEqual(emitted, [["submitted", { messageInfos: [] }], ["submitted", {}], ["submitted", {}]]);
    assert.equal(moqui.responseHasErrors({ errors: "" }), false);
    assert.equal(moqui.responseHasErrors({ errors: [] }), false);
    assert.equal(moqui.responseHasErrors("text"), false);
});

// F7 (plans/archive/MR-Upgrade-Framework.md): a form in a keep-open dialog that saves leaves the dialog open: the answer's screen is not
// gone to and a hide of the dialog does nothing, the form starts again but for the keep-values fields, the first field is focused
// and the screen behind loads again (only the form's reload container when it names one); the dialog made again on the same
// screen takes the kept values once, and its forms start with them. A refusal changes nothing.
test("a keep-open dialog stays after a save, its form started again but for the kept fields, and the screen behind loads again", () => {
    const comp = qvt.components["m-form"];
    const keep = moqui.keepOpen;
    assert.deepEqual(comp.inject.mKeepOpen, { default: null });
    assert.ok(qvt.components["m-container-dialog"].template.includes(':data-dialog-id="id || undefined"'));
    assert.ok(qvt.components["m-dynamic-dialog"].template.includes(':data-dialog-id="id || undefined"'));
    assert.deepEqual(qvt.components["m-container-dialog"].provide.call({ keepOpen: true, me: 1 }).mKeepOpen.me, 1);
    assert.equal(qvt.components["m-container-dialog"].provide.call({ keepOpen: false }).mKeepOpen, null);
    const log = [];
    const dialog = { id: "AddLineDialog", keepValues: "partyId, fromDate", $root: { currentLinkUrl: "/qapps/app/Lines", reloadSubscreens: () => log.push("reload page") },
        $refs: { dialog: { focusFirst: () => log.push("focus first") } }, $nextTick: (fn) => fn() };
    const make = (extra) => Object.assign({ $root: { setUrl: (url) => log.push("go " + url), hideContainer: (id) => log.push("hide " + id), reloadContainer: (id) => log.push("reload " + id) },
        staysAfter: comp.methods.staysAfter, submitHideId: null, submitReloadId: null, submitMessage: "Saved", mSubmitHide: null, mKeepOpen: dialog, fieldErrors: {}, focusRefused() {},
        fields: { partyId: "P1", productId: "W1", fromDate: "2026-12-09" }, fieldsOriginal: { partyId: "", productId: "", fromDate: "" }, $emit: (name) => log.push(name) }, extra);
    try {
        const form = make({ submitHideId: "AddLineDialog" });
        comp.methods.handleResponse.call(form, { screenUrl: "/qapps/app/Line?lineId=L1", messageInfos: [] });
        assert.deepEqual(log.splice(0), ["focus first", "reload page", "submitted"]);
        assert.equal(dialog.$root.reloadTarget, true, "a reload of the same URL, which a cached server-static screen makes again");
        assert.deepEqual(form.fields, { partyId: "P1", productId: "", fromDate: "2026-12-09" });
        assert.deepEqual(keep.entries.AddLineDialog.values, { partyId: "P1", fromDate: "2026-12-09" });
        // what the user types before the page comes again goes with the dialog made anew, as typed
        form.fields.productId = "W2";
        keep.leaving(dialog);
        assert.deepEqual(keep.entries.AddLineDialog.typed, { productId: "W2" });
        keep.entries = {};
        // a refusal: the dialog as it was
        const refused = make();
        comp.methods.handleResponse.call(refused, { errors: ["no"] });
        assert.deepEqual(log.splice(0), []);
        assert.equal(refused.fields.productId, "W1");
        // a form with a reload container loads only that, and the dialog stays as it is: nothing kept to open it again
        comp.methods.handleResponse.call(make({ submitReloadId: "Lines" }), {});
        assert.deepEqual(log.splice(0), ["reload Lines", "focus first", "submitted"]);
        assert.deepEqual(keep.entries, {});
        // a link's hidden form, or a row form of a list in the dialog, goes where its answer says
        const linkForm = document.createElement("form");
        linkForm.className = "m-link-form";
        comp.methods.handleResponse.call(make({ $refs: { qForm: { $el: linkForm } } }), { screenUrl: "/qapps/app/Line?lineId=L2" });
        assert.deepEqual(log.splice(0), ["go /qapps/app/Line?lineId=L2", "submitted"]);
        // the dialog made again on that screen opens with the kept values, once; another screen or after 30 s, not
        keep.put("AddLineDialog", { partyId: "P1" }, "/qapps/app/Lines", 1000);
        const again = { id: "AddLineDialog", $root: { currentLinkUrl: "/qapps/app/Lines" }, isShown: false, keptValues: null };
        assert.equal(keep.reopen(again), false, "too late");
        keep.put("AddLineDialog", { partyId: "P1" }, "/qapps/app/Lines");
        assert.equal(keep.take("AddLineDialog", "/qapps/app/Other"), null);
        keep.put("AddLineDialog", { partyId: "P1" }, "/qapps/app/Lines");
        keep.entries.AddLineDialog.typed = { productId: "W2" };
        assert.equal(keep.reopen(again), true);
        assert.deepEqual([again.isShown, again.keptValues, again.keptTyped], [true, { partyId: "P1" }, { productId: "W2" }]);
        assert.equal(keep.reopen(again), false, "taken once");
        // its form starts with them, for the fields it has: the kept as its first values, the typed as typed
        const fresh = { mKeepOpen: again, fields: { partyId: "", productId: "" }, fieldsOriginal: { partyId: "", productId: "" }, validationErrorsInitial: null };
        comp.created.call(fresh);
        assert.deepEqual([fresh.fields, fresh.fieldsOriginal], [{ partyId: "P1", productId: "W2" }, { partyId: "P1", productId: "" }]);
        // closed by the user: nothing kept
        keep.put("AddLineDialog", { partyId: "P1" }, "/qapps/app/Lines");
        keep.close(again);
        assert.equal(again.keptValues, null);
        assert.equal(keep.entries.AddLineDialog, undefined);
        // a form outside a keep-open dialog goes where the answer says, as before
        comp.methods.handleResponse.call(make({ mKeepOpen: null }), { screenUrl: "/qapps/app/Line?lineId=L1" });
        assert.deepEqual(log.splice(0), ["go /qapps/app/Line?lineId=L1", "submitted"]);
    } finally {
        keep.entries = {};
    }
});

test("shell indicators: set, update, a note, remove, plain text only, and every one cleared by the sign-out hook", () => {
    const indicators = moqui.shellIndicators;
    indicators.clear();
    assert.equal(indicators.set("bad key", { label: "x" }), false, "a key is letters, digits, _ and -");
    assert.equal(indicators.set("empty", { label: "  " }), false, "an indicator has a label");
    assert.equal(indicators.set("spec", { label: "<img src=x onerror=alert(1)>Spec‮\u0007 one", icon: "bad icon!", tone: "purple",
        action: "javascript:alert(1)", title: "Spec\ntitle" }), true);
    let item = indicators.get("spec");
    assert.equal(item.label, "<img src=x onerror=alert(1)>Spec one", "controls and bidi overrides gone; markup is only text, shown as text");
    assert.equal(item.icon, "sym_o_info");
    assert.equal(item.tone, "primary");
    assert.equal(item.url, null, "an action is a path of this site, or a function");
    assert.equal(item.title, "Spec title");
    indicators.set("spec", { label: "Spec two", tone: "positive", action: { url: "/qapps/maps/Browse?panel=live" }, sequence: 5 });
    indicators.set("another", { label: "Another", action: { url: "//evil.example/x" } });
    assert.equal(indicators.get("another").url, null);
    indicators.note("spec", "sending here");
    assert.deepEqual(indicators.list().map((one) => one.text), ["Another", "Spec two · sending here"], "in sequence order, with a note");
    // a set of the same key keeps its note; remove takes the indicator off
    indicators.set("spec", { label: "Spec three", sequence: 5 });
    assert.equal(indicators.list()[1].text, "Spec three · sending here");
    indicators.remove("another");
    assert.deepEqual(indicators.list().map((one) => one.key), ["spec"]);
    // a click: the path through the shell's setUrl, or the function
    const vm = makeRoot({}, { userId: "U1" });
    const went = [];
    vm.setUrl = (url) => went.push(url);
    indicators.set("spec", { label: "Spec", action: { url: "/qapps/maps/Browse?panel=live" } });
    vm.indicatorClick({ key: "spec" });
    let clicked = 0;
    indicators.set("callback", { label: "Callback", action: { onClick: () => { clicked++; } } });
    vm.indicatorClick({ key: "callback" });
    assert.deepEqual(went, ["/qapps/maps/Browse?panel=live"]);
    assert.equal(clicked, 1);
    assert.deepEqual(vm.shellIndicatorList.map((one) => one.key), ["callback", "spec"]);
    // one of the screen's own place is a button after its path, and no chip
    indicators.set("leave", { label: "Leave", place: "screen", action: () => { clicked++; } });
    indicators.set("elsewhere", { label: "Elsewhere", place: "footer" });
    assert.deepEqual(vm.screenIndicatorList.map((one) => one.key), ["leave"]);
    assert.deepEqual(vm.shellIndicatorList.map((one) => one.key), ["callback", "elsewhere", "spec"]);
    vm.indicatorClick({ key: "leave" });
    assert.equal(clicked, 2);
    // a sign-out (logoutClick runs moqui.beforeLogoutHooks) clears every one, and their notes
    Array.from(moqui.beforeLogoutHooks).forEach((hook) => hook());
    assert.deepEqual(indicators.list(), []);
    indicators.set("spec", { label: "Spec" });
    assert.equal(indicators.list()[0].text, "Spec", "no note left");
    indicators.clear();
});

test("the browser's tabs share a user's session token, and a tab of another user is loaded anew", () => {
    const sent = [];
    const tab = (userId) => {
        const vm = makeRoot({ sessionToken: "T1" }, { userId, reloads: 0, sessionTokenBc: { postMessage: (message) => sent.push(message) } });
        vm.leaveToUser = () => { vm.reloads++; };
        return vm;
    };
    const saved = moqui.sessionToken;
    try {
        const mine = tab("U1"), other = tab("U2"), nobody = tab("");
        mine.getCsrfToken({ headers: { get: () => "T2" } });
        nobody.shareSessionToken();
        assert.deepEqual(sent, [{ token: "T2", userId: "U1" }], "a page nobody is signed in to tells nothing");
        const again = tab("U1");
        for (const vm of [again, other, nobody]) vm.receiveBcCsrfToken({ data: sent[0] });
        assert.deepEqual([again.moquiSessionToken, again.reloads], ["T2", 0]);
        assert.deepEqual([other.moquiSessionToken, other.reloads], ["T1", 1]);
        assert.deepEqual([nobody.moquiSessionToken, nobody.reloads], ["T2", 0]);
        for (const data of ["T3", null, { token: "T3" }]) again.receiveBcCsrfToken({ data });
        assert.deepEqual([again.moquiSessionToken, again.reloads], ["T2", 0], "a token that does not say whose it is");
    } finally { moqui.sessionToken = saved; }
});

test("what waits for a sign-in goes once another tab says that the same user has a session: not by a new token in the 401 itself, nor in a page of the user before", async () => {
    const saved = { fetch: window.fetch, token: moqui.sessionToken, on: moqui.onSessionToken, error: moqui.handleAjaxError }, tokens = [];
    const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    const until = async (check, what) => { for (let n = 0; n < 400; n++) { if (check()) return; await pause(5); } assert.fail("waited for " + what); };
    const queue = await moqui.pageQueue.ready();
    const says = () => queue.waiting("Chore:1").map((one) => one.state).join();
    let isSignedIn = false;
    try {
        moqui.claimUnsent("U1");
        const vm = makeRoot({ sessionToken: "T1" }, { userId: "U1", ofUserBefore: false, sessionTokenBc: { postMessage() {} } });
        moqui.onSessionToken = (token) => { if (token !== vm.moquiSessionToken) vm.setSessionToken(token, true); };
        moqui.handleAjaxError = () => {};
        window.fetch = async (url, init) => {
            tokens.push(new Headers(init.headers).get("X-CSRF-Token"));
            return new Response(isSignedIn ? "{}" : '{"errors":"Not signed in"}', { status: isSignedIn ? 200 : 401, headers: { "Content-Type": "application/json", "X-CSRF-Token": "T" + (tokens.length + 1) } });
        };
        queue.TIMES.retryMs = [30];
        await queue.send({ record: "Chore:1", key: "done", path: "/apps/Chores/done" });
        await until(() => says() === "held", "it to be held");
        await pause(150);
        assert.deepEqual([says(), tokens.length, vm.moquiSessionToken], ["held", 1, "T2"]);
        vm.ofUserBefore = true;
        vm.receiveBcCsrfToken({ data: { token: "T2", userId: "U1" } });
        await pause(150);
        assert.deepEqual([says(), tokens.length], ["held", 1]);
        vm.ofUserBefore = false;
        isSignedIn = true;
        vm.receiveBcCsrfToken({ data: { token: "T5", userId: "U1" } });
        await until(() => !says(), "it to go");
        assert.deepEqual(tokens.slice(1), ["T5"]);
    } finally {
        window.fetch = saved.fetch;
        moqui.sessionToken = saved.token;
        moqui.onSessionToken = saved.on;
        moqui.handleAjaxError = saved.error;
        await moqui.forgetUnsent();
    }
});

test("a page tells the other tabs whose session it has as it loads, the one after a login as another user too", () => {
    const sent = [], channels = [];
    const saved = { channel: window.BroadcastChannel, token: moqui.sessionToken, vue: moqui.webrootVue, on: moqui.onSessionToken };
    window.BroadcastChannel = class { constructor(name) { channels.push(name); } postMessage(message) { sent.push(message); } close() {} };
    try {
        for (const [userId, sessionToken] of [["U1", "T1"], ["U2", "T2"], ["", "T3"]]) {
            const config = { basePath: "/apps", linkBasePath: "/qapps", appRootPath: "", userId, sessionToken };
            const vm = makeRoot(config, { $q: { dark: { set() {} } }, addPluginsWait() {}, shellKeyBindings: () => [] });
            qvt.rootOptions(config).created.call(vm);
        }
        assert.deepEqual(sent, [{ token: "T1", userId: "U1" }, { token: "T2", userId: "U2" }]);
        assert.equal(new Set(channels).size, 1);
    } finally {
        window.BroadcastChannel = saved.channel;
        moqui.sessionToken = saved.token; moqui.webrootVue = saved.vue; moqui.onSessionToken = saved.on;
    }
});

test("a token whose answer goes to another page is not told to the other tabs", () => {
    const sent = [], saved = moqui.sessionToken;
    const vm = makeRoot({ sessionToken: "T1" }, { userId: "U1", sessionTokenBc: { postMessage: (message) => sent.push(message.token) } });
    try {
        vm.getCsrfToken({ headers: { get: () => "T2" } }, { redirectUrl: "/qapps" });
        assert.deepEqual([vm.moquiSessionToken, sent], ["T2", []]);
        vm.getCsrfToken({ headers: { get: () => "T3" } }, { screenUrl: "/qapps" });
        assert.deepEqual([vm.moquiSessionToken, sent], ["T3", ["T3"]]);
    } finally { moqui.sessionToken = saved; }
});

// Runs work with a shell that signs out: what it told, where it went, and what of the user it ended (push, the crypto store, a hook).
const signingOut = async (scope, work) => {
    const saved = { scope: moqui.storageScope, request: moqui.request, push: moqui.push, crypto: moqui.crypto };
    delete globalThis.moquiDesktop;
    const seen = { told: [], went: [], ended: [] };
    const hook = () => seen.ended.push("hook");
    const shell = () => {
        const vm = makeRoot({}, { userId: "U1" });
        vm.leaveTo = (url) => seen.went.push(url);
        vm.$q = { notify: (note) => seen.told.push(note.type) };
        vm.shell = Object.assign({}, vm.shell, { logoutUrl: "/Login/logout" });
        return vm;
    };
    try {
        moqui.storageScope = scope;
        moqui.push = { endHere: async () => { seen.ended.push("push"); } };
        moqui.crypto = { close: async () => { seen.ended.push("crypto"); } };
        moqui.beforeLogoutHooks.add(hook);
        moqui.claimUnsent("U1");
        await work(seen, shell);
    } finally {
        moqui.beforeLogoutHooks.delete(hook);
        moqui.request = saved.request;
        moqui.push = saved.push;
        moqui.crypto = saved.crypto;
        moqui.removeUnsent();
        await moqui.draftSeal.forget();
        [":moqui.drafts.turn", ":moqui.unsent.user"].forEach((key) => localStorage.removeItem(scope + key));
        moqui.storageScope = saved.scope;
    }
};

test("a sign-out ends what the browser has of the user once the server answered, and nothing when it did not", () => signingOut("s6", async (seen, shell) => {
    const vm = shell();
    const draft = () => moqui.drafts.get("boss.chat.draft.R1");
    await moqui.drafts.put("boss.chat.draft.R1", "unsent");
    // no answer, a refusal of the server, and a sign-out that failed there: still signed in, and all as it was
    for (const status of [0, 503, 400]) {
        moqui.request = () => Promise.reject({ ok: false, status });
        await vm.signOutNow();
        assert.equal(draft(), "unsent", "status " + status);
        assert.equal(await moqui.drafts.put("boss.chat.draft.R2", "written after " + status), true, "a later draft is kept too");
        assert.equal(moqui.unsentCount(), 2);
        assert.deepEqual(seen.ended, [], "push, the crypto store and the hooks go on");
        assert.deepEqual(seen.went, [], "the page stays");
    }
    assert.deepEqual(seen.told, ["negative", "negative", "negative"]);
    // it answers, though the browser takes itself for offline
    const asked = [];
    moqui.request = (url) => { asked.push(url, moqui.unsentCount(), seen.ended.length); return Promise.resolve({ status: 200, json: { redirectUrl: "https://id.example.com/end" } }); };
    Object.defineProperty(navigator, "onLine", { get: () => false, configurable: true });
    try { await vm.signOutNow(); } finally { delete navigator.onLine; }
    assert.deepEqual(asked, ["/Login/logout", 2, 0], "nothing was ended before the answer");
    assert.equal(moqui.unsentCount(), 0);
    assert.deepEqual(seen.ended.slice().sort(), ["crypto", "hook", "push"]);
    assert.deepEqual(seen.went, ["https://id.example.com/end"]);
    // a session that had ended by itself is signed out as well
    moqui.claimUnsent("U1");
    await moqui.drafts.put("boss.chat.draft.R1", "unsent");
    moqui.request = () => Promise.reject({ ok: false, status: 401 });
    await shell().signOutNow();
    assert.equal(moqui.unsentCount(), 0);
    assert.equal(seen.went[1], "/");
}));

test("a second click on Logout waits for the first, whose address it goes to, in a browser with no AbortSignal.timeout too", () => signingOut("s9", async (seen, shell) => {
    const timeout = AbortSignal.timeout, vm = shell(), asked = [];
    let answer = null;
    // the server signs out once: asked again it knows nobody
    moqui.request = (url, options) => {
        asked.push(options.signal instanceof AbortSignal);
        return asked.length === 1 ? new Promise((resolve) => { answer = resolve; }) : Promise.reject({ ok: false, status: 401 });
    };
    const click = () => vm.logoutClick({ preventDefault() {}, currentTarget: null });
    AbortSignal.timeout = undefined;
    try {
        const clicks = [click(), click()];
        await new Promise((resolve) => setTimeout(resolve, 20));
        answer({ status: 200, json: { redirectUrl: "https://id.example.com/end" } });
        await Promise.all(clicks);
        await click();
    } finally { AbortSignal.timeout = timeout; }
    assert.deepEqual(asked, [true]);
    assert.deepEqual(Array.from(new Set(seen.went)), ["https://id.example.com/end"]);
    assert.deepEqual(seen.told, []);
}));

test("the server's indicators: set from /shellIndicators, one no longer answered taken off, and read again on a push they name", async () => {
    const indicators = moqui.shellIndicators;
    indicators.clear();
    indicators.set("local", { label: "A screen's own" });
    const vm = makeRoot({}, { userId: "U1" });
    const asked = [];
    let answer = { indicators: [{ key: "locationSharing", label: "Sharing location (2)", icon: "sym_o_share_location", tone: "positive",
        url: "/qapps/maps/Browse?panel=live", refreshInSeconds: 3600 }],
        refreshOn: [{ topicPrefix: "locationShare:", events: ["started", "changed", "ended"] }] };
    const request = moqui.request;
    moqui.request = (url) => { asked.push(url); return Promise.resolve({ json: answer }); };
    try {
        await vm.loadShellIndicators();
        assert.deepEqual(asked, ["/shellIndicators"]);
        assert.deepEqual(indicators.list().map((one) => [one.key, one.text]), [["local", "A screen's own"], ["locationSharing", "Sharing location (2)"]]);
        assert.equal(indicators.get("locationSharing").url, "/qapps/maps/Browse?panel=live");
        assert.equal(vm.indicatorRefreshFor("locationShare:S1", { message: '{"event":"ended","shareId":"S1"}' }), true);
        assert.equal(vm.indicatorRefreshFor("locationShare:S1", { message: { event: "position" } }), false, "a position push is not a reason to ask again");
        assert.equal(vm.indicatorRefreshFor("chatRoom:R1", { message: { event: "ended" } }), false);
        // the next answer has none: the server's is taken off, a screen's own stays
        answer = { indicators: [], refreshOn: answer.refreshOn };
        await vm.loadShellIndicators();
        assert.deepEqual(indicators.list().map((one) => one.key), ["local"]);
        assert.equal(vm.indicatorRefreshFor("locationShare:S2", { message: { event: "started" } }), true, "a share started elsewhere is still heard of");
        // an older answer that comes after a newer one is not taken
        let release = null;
        const older = { indicators: [{ key: "locationSharing", label: "Sharing location" }], refreshOn: [] };
        moqui.request = () => new Promise((resolve) => { release = () => resolve({ json: older }); });
        const first = vm.loadShellIndicators();
        moqui.request = () => Promise.resolve({ json: { indicators: [], refreshOn: answer.refreshOn } });
        await vm.loadShellIndicators();
        release();
        await first;
        assert.deepEqual(indicators.list().map((one) => one.key), ["local"]);
    } finally {
        moqui.request = request;
        clearTimeout(vm.indicatorTimer);
        indicators.clear();
    }
});

test("in the Android app the location chip says sending from this phone while the app's service sends, and not once it stops", async () => {
    const indicators = moqui.shellIndicators;
    indicators.clear();
    const vm = makeRoot({}, { userId: "U1" });
    const had = Object.getOwnPropertyDescriptor(window, "moquiDesktop");
    let sending = ["S1"];
    Object.defineProperty(window, "moquiDesktop", { configurable: true, value: { location: { status: () => Promise.resolve(sending) } } });
    const request = moqui.request;
    moqui.request = () => Promise.resolve({ json: { indicators: [{ key: "locationSharing", label: "Sharing location" }], refreshOn: [] } });
    const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
    try {
        await vm.loadShellIndicators();
        await settle();
        assert.equal(indicators.get("locationSharing") && indicators.list()[0].text, "Sharing location · sending from this phone");
        // the service stopped with Maps closed: the next load takes the note off
        sending = [];
        await vm.loadShellIndicators();
        await settle();
        assert.equal(indicators.list()[0].text, "Sharing location");
        // a page's own words (Browse's "sending here", noteFrom by source) are left as they are
        indicators.noteFrom("locationSharing", "maps", "sending here");
        await vm.loadShellIndicators();
        await settle();
        assert.equal(indicators.list()[0].text, "Sharing location · sending here");
    } finally {
        moqui.request = request;
        clearTimeout(vm.indicatorTimer);
        if (had) Object.defineProperty(window, "moquiDesktop", had); else delete window.moquiDesktop;
        indicators.clear();
    }
});

test("the shell components compile and the header has each element of the design", () => {
    const shell = qvt.components["m-qapps-root"].template;
    ["m-launcher", "m-app-screens", "m-search", "m-quick-create-menu", "m-account"].forEach((id) => assert.match(shell, new RegExp('id="' + id + '"'), id));
    // the tray and then the call dock close the page container
    assert.match(shell, /<m-shell-tray v-if="trayScreens.length"><\/m-shell-tray>\n {8}<m-call-dock v-if="callsOn"><\/m-call-dock>\n {4}<\/q-page-container>/);
    assert.match(shell, /<m-shell-palette><\/m-shell-palette>/);
    // the shell indicators, a chip each, at every density, with responsive labels
    assert.match(shell, /<q-space><\/q-space>\n\n {8}<q-chip v-for="indicator in shellIndicatorList"/);
    assert.match(shell, /<span class="m-shell-indicator-label gt-xs">\{\{indicator.text\}\}<\/span>/);
    // a handheld screen: no drawer, menu button, or launcher; of the header's buttons only the account; the title at every width
    assert.match(shell, /<q-drawer v-if="!handheld"/);
    assert.match(shell, /<q-btn v-if="!handheld" flat round dense icon="menu"/);
    assert.match(shell, /<q-btn v-if="!handheld" flat dense no-caps id="m-launcher"/);
    assert.match(shell, /<template v-if="!handheld">\n {8}<q-btn flat dense no-caps id="m-search"/);
    assert.match(shell, /<\/template>\n {8}<q-btn flat round dense id="m-account"/);
    assert.match(shell, /id="m-app-screens" class="m-app-screens text-weight-medium" :class="handheld \? '' : 'gt-xs'"/);
    // the notify-history menu only without a Notifications tab
    assert.match(shell, /<q-btn v-if="!shellValues.trayNotifications" flat round dense icon="notifications" :aria-label="labels.notifyHistory">/);
    // the icon-only buttons are named for a screen reader, not by their icon ligature; the launcher opens the AppList
    assert.match(shell, /icon="menu" :aria-label="labels.menu"/);
    assert.match(shell, /id="m-launcher" class="q-mx-xs" :aria-label="labels.allApplications" @click="setUrl\(linkBasePath \+ '\/AppList'\)"/);
    assert.match(shell, /id="m-search" icon="sym_o_search" :aria-label="labels.search"/);
    assert.match(shell, /id="m-quick-create-menu" icon="sym_o_add" :aria-label="labels.quickCreate"/);
    assert.match(shell, /:icon="counter.icon" :aria-label="counter.label"/);
    assert.match(shell, /icon="help_outline" :aria-label="labels.documentation"/);
    assert.match(shell, /id="m-account" :aria-label="userFullName \|\| labels.account"/);
    assert.match(qvt.components["m-shell-tray"].template, /<q-card id="m-tray"/);
    assert.match(qvt.components["m-shell-tray"].template, /:aria-label="\$root\.labels\.closeTray"/);
    assert.match(qvt.components["m-container-dialog"].template, /:aria-label="!buttonText \? \(tooltip \|\| title\) : undefined"/);
    assert.match(qvt.components["m-shell-quick-create"].template, /id="m-quick-create"/);
});

test("a preference applies at once: dark mode, the drawer, the key overrides and the density; the start app opens on /qapps alone", () => {
    const savedConfig = qvt.config;
    // Density toggles a class on the real body. The page cannot replace document, so the class is cleared afterwards.
    qvt.config = { preferences: { OTHER: "x" } };
    let dark = null;
    moqui.webrootVue = { $q: { dark: { set: (value) => { dark = value; } } }, leftOpen: false };
    try {
        moqui.applyPreference("QUASAR_DARK", "true");
        assert.equal(dark, true);
        moqui.applyPreference("QUASAR_LEFT_OPEN", "true");
        assert.equal(moqui.webrootVue.leftOpen, true);
        moqui.applyPreference("SHELL_DENSITY", "compact");
        assert.ok(document.body.classList.contains("m-density-compact"));
        assert.equal(qvt.config.density, "compact");
        // the X-Moqui-Preferences answer of a request is a map, applied the same way
        moqui.onPreferences({ SHELL_DENSITY: "comfortable", KEYMAP: '{"global": {"palette": "Mod+P"}}', NEW_KEY: "v" });
        assert.ok(!document.body.classList.contains("m-density-compact"));
        assert.deepEqual(keymap.overrides, { global: { palette: "Mod+P" } });
        assert.deepEqual(qvt.config.preferences, { OTHER: "x", QUASAR_DARK: "true", QUASAR_LEFT_OPEN: "true", SHELL_DENSITY: "comfortable",
            KEYMAP: '{"global": {"palette": "Mod+P"}}', NEW_KEY: "v" });
        // a saved find that the page's link names and that is not used is said once for the page, and again for another link's
        const said = [], notifyMessages = moqui.notifyMessages;
        moqui.notifyMessages = (messages) => said.push(messages[0]);
        try {
            const page = (path, formListFindId) => Object.assign(moqui.webrootVue, { currentPath: path, currentParameters: { formListFindId, pageIndex: "0" } });
            page("/qapps/Orders", "F1"); moqui.onSavedFindNotUsed(); moqui.onSavedFindNotUsed();
            page("/qapps/Orders", "F2"); moqui.onSavedFindNotUsed();
            page("/qapps/Home", undefined); moqui.onSavedFindNotUsed();
            assert.equal(said.length, 2);
            assert.ok(said.every((one) => one.type === "info" && one.message === said[0].message));
        } finally { moqui.notifyMessages = notifyMessages; }
        moqui.applyPreference("KEYMAP", "");
        assert.deepEqual(keymap.overrides, {});
        assert.equal(qvt.config.preferences.KEYMAP, undefined, "an empty value is removed");
        // SHELL_START_APP
        assert.equal(moqui.startPath("/qapps", "/qapps", "Hub"), "/qapps/Hub");
        assert.equal(moqui.startPath("/qapps/", "/qapps", "Hub"), "/qapps/Hub");
        assert.equal(moqui.startPath("/qapps/Orders/Order", "/qapps", "Hub"), "/qapps/Orders/Order");
        assert.equal(moqui.startPath("/qapps", "/qapps", ""), "/qapps");
    } finally {
        delete moqui.webrootVue;
        qvt.config = savedConfig;
        document.body.classList.remove("m-density-compact");
    }
});

test("the appearance applies at once: the scheme and font sheets, the tokens, a checked accent color and the body classes", () => {
    const savedConfig = qvt.config;
    // Link elements stay detached stand-ins, so the browser does not fetch the scheme or font sheets.
    // Tokens and body classes are read off the real document and cleared afterwards. A removed custom
    // property reads as "" here; the Node stand-in stored the value as missing.
    const links = {};
    const realCreate = document.createElement.bind(document);
    const realAppend = document.head.appendChild.bind(document.head);
    const realGet = document.getElementById.bind(document);
    const link = () => ({ id: "", attrs: {}, getAttribute(name) { return this.attrs[name]; }, setAttribute(name, value) { this.attrs[name] = value; },
        remove() { delete links[this.id]; } });
    document.createElement = (tag) => tag === "link" ? link() : realCreate(tag);
    document.head.appendChild = (element) => {
        if (element && element.attrs) { links[element.id] = element; return element; }
        return realAppend(element);
    };
    document.getElementById = (id) => links[id] || realGet(id);
    const htmlProp = (name) => document.documentElement.style.getPropertyValue(name);
    const bodyProp = (name) => document.body.style.getPropertyValue(name);
    qvt.config = { preferences: {}, appearance: {
        colorSchemes: [{ id: "DEFAULT", custom: false }, { id: "SLATE", custom: true, version: "v1" }],
        fonts: [{ id: "INTER", kind: "sans", family: "Inter, sans-serif", stylesheet: "https://fonts.example/inter.css" }, { id: "SYSTEM_MONO", kind: "mono", family: "monospace" }],
        values: { THEME_COLOR_SCHEME: "SLATE", THEME_SIZE_LARGE: "1.25", THEME_RADIUS: "square" } } };
    try {
        moqui.applyAppearanceAll();
        assert.equal(links["m-color-scheme"].attrs.href, "/apps/colorSchemeCss?colorSchemeId=SLATE&v=v1");
        assert.equal(htmlProp("--m-fs-large-scale"), "1.25");
        assert.ok(document.body.classList.contains("m-radius-square"));
        // a scheme without colors is the theme's own: no sheet
        moqui.applyPreference("THEME_COLOR_SCHEME", "DEFAULT");
        assert.equal(links["m-color-scheme"], undefined);
        moqui.applyPreference("THEME_FONT_BODY", "INTER");
        assert.equal(htmlProp("--m-font-body"), "Inter, sans-serif");
        assert.equal(links["m-font-body"].attrs.href, "https://fonts.example/inter.css");
        moqui.applyPreference("THEME_FONT_MONO", "SYSTEM_MONO");
        assert.equal(links["m-font-mono"], undefined, "a system font links no sheet");
        moqui.applyPreference("THEME_FONT_BODY", "");
        assert.equal(htmlProp("--m-font-body"), "");
        assert.equal(links["m-font-body"], undefined);
        // a size outside the steps, and 100%, are the default
        moqui.applyPreference("THEME_SIZE_SMALL", "3");
        assert.equal(htmlProp("--m-fs-small-scale"), "");
        moqui.applyPreference("THEME_SIZE_SMALL", "1.1");
        assert.equal(htmlProp("--m-fs-small-scale"), "1.1");
        moqui.applyPreference("THEME_LINE_HEIGHT", "relaxed");
        assert.equal(htmlProp("--m-line-height"), "1.75");
        // the accent colors only when they are CSS colors, over the scheme and the brand: the light one for dark mode too until
        // the dark one is set
        const accent = () => (document.getElementById("m-accent") || {}).textContent || "";
        moqui.applyPreference("THEME_PRIMARY_COLOR", "#336699");
        assert.match(accent(), /html body:not\(\.body--dark\) \{ --q-primary:#336699 !important; \}/);
        assert.match(accent(), /html body\.body--dark \{ --q-primary:#336699 !important; --m-accent-dark-link:color-mix\(in srgb, #336699 60%, white\); \}/);
        assert.equal(bodyProp("--q-primary"), "", "not on the body, where it would be both modes");
        moqui.applyPreference("THEME_PRIMARY_COLOR_DARK", "#99ccff");
        assert.match(accent(), /:not\(\.body--dark\) \{ --q-primary:#336699 !important; \}/);
        assert.match(accent(), /body\.body--dark \{ --q-primary:#99ccff !important; --m-accent-dark-link:color-mix\(in srgb, #99ccff 60%, white\); \}/);
        moqui.applyPreference("THEME_PRIMARY_COLOR_DARK", "");
        moqui.applyPreference("THEME_PRIMARY_COLOR", "red; background:url(x)");
        assert.equal(document.getElementById("m-accent"), null);
        assert.ok(moqui.isCssColor("oklch(0.6 0.15 250)") && moqui.isCssColor("rgb(10, 20, 30)") && !moqui.isCssColor("var(--x)"));
        moqui.applyPreference("THEME_MOTION", "reduce");
        moqui.applyPreference("THEME_LINKS_UNDERLINE", "true");
        moqui.applyPreference("THEME_RADIUS", "");
        assert.deepEqual([...document.body.classList].filter((name) => name.startsWith("m-")).sort(), ["m-links-underline", "m-motion-reduce"]);
        assert.deepEqual(qvt.config.appearance.values, { THEME_COLOR_SCHEME: "DEFAULT", THEME_SIZE_LARGE: "1.25", THEME_FONT_MONO: "SYSTEM_MONO",
            THEME_SIZE_SMALL: "1.1", THEME_LINE_HEIGHT: "relaxed", THEME_PRIMARY_COLOR: "red; background:url(x)", THEME_MOTION: "reduce",
            THEME_LINKS_UNDERLINE: "true" }, "the values are what the user saved, a bad color kept but not applied");
        // QUASAR_DARK auto follows the system
        let dark = null;
        moqui.webrootVue = { $q: { dark: { set: (value) => { dark = value; } } } };
        moqui.applyPreference("QUASAR_DARK", "auto");
        assert.equal(dark, "auto");
        assert.match(qvt.components["m-qapps-root"].template, /<m-appearance-dialog><\/m-appearance-dialog>/);
        assert.match(qvt.components["m-qapps-root"].template, /id="m-account-appearance"/);
    } finally {
        delete moqui.webrootVue;
        qvt.config = savedConfig;
        document.createElement = realCreate;
        document.head.appendChild = realAppend;
        document.getElementById = realGet;
        ["--m-fs-large-scale", "--m-fs-small-scale", "--m-font-body", "--m-line-height"].forEach((name) => document.documentElement.style.removeProperty(name));
        ["m-accent", "m-scheme-colors"].forEach((id) => { const style = realGet(id); if (style) style.remove(); });
        ["m-radius-square", "m-radius-round", "m-links-underline", "m-motion-reduce", "m-motion-full"].forEach((name) => document.body.classList.remove(name));
    }
});

test("the theme's appearance: its default scheme and the scheme's fonts, the user's color overrides, and the keys its policy locks", () => {
    const savedConfig = qvt.config;
    const links = {};
    const realCreate = document.createElement.bind(document);
    const realAppend = document.head.appendChild.bind(document.head);
    const realGet = document.getElementById.bind(document);
    const link = () => ({ id: "", attrs: {}, getAttribute(name) { return this.attrs[name]; }, setAttribute(name, value) { this.attrs[name] = value; },
        remove() { delete links[this.id]; } });
    document.createElement = (tag) => tag === "link" ? link() : realCreate(tag);
    document.head.appendChild = (element) => {
        if (element && element.attrs) { links[element.id] = element; return element; }
        return realAppend(element);
    };
    document.getElementById = (id) => links[id] || realGet(id);
    const htmlProp = (name) => document.documentElement.style.getPropertyValue(name);
    qvt.config = { preferences: {}, appearance: {
        colorSchemes: [{ id: "PLAIN", custom: false }, { id: "LAB", custom: true, version: "v2", fonts: { body: "INTER" } }],
        fonts: [{ id: "INTER", kind: "sans", family: "Inter, sans-serif", stylesheet: "https://fonts.example/inter.css" },
            { id: "SERIF", kind: "serif", family: "Georgia, serif" }],
        defaultSchemeId: "LAB", values: {}, policy: { accent: false, lockedKeys: ["THEME_PRIMARY_COLOR", "THEME_PRIMARY_COLOR_DARK"] } } };
    try {
        // no scheme of the user's: the theme's default, with its font
        moqui.applyAppearanceAll();
        assert.equal(moqui.appearanceScheme().id, "LAB");
        assert.equal(links["m-color-scheme"].attrs.href, "/apps/colorSchemeCss?colorSchemeId=LAB&v=v2");
        assert.equal(htmlProp("--m-font-body"), "Inter, sans-serif");
        assert.equal(links["m-font-body"].attrs.href, "https://fonts.example/inter.css");
        // the user's font wins over the scheme's; leaving it gives the scheme's back
        moqui.applyPreference("THEME_FONT_BODY", "SERIF");
        assert.equal(htmlProp("--m-font-body"), "Georgia, serif");
        assert.equal(links["m-font-body"], undefined);
        moqui.applyPreference("THEME_FONT_BODY", "");
        assert.equal(htmlProp("--m-font-body"), "Inter, sans-serif");
        // another scheme takes its fonts away with it
        moqui.applyPreference("THEME_COLOR_SCHEME", "PLAIN");
        assert.equal(links["m-color-scheme"], undefined);
        assert.equal(htmlProp("--m-font-body"), "");
        // the user's own tokens over the scheme, by the rules of a scheme's sheet
        moqui.applyPreference("THEME_COLOR_OVERRIDES", JSON.stringify({ primary: { light: "#c00" }, "header-bg": { light: "linear-gradient(#fff, #eee)" },
            text: { light: "red; }" }, "panel-bg": { dark: "#101010" }, link: { dark: "#9cf" }, page: "#fff" }));
        const overrides = realGet("m-scheme-colors").textContent;
        assert.equal(overrides, "html body:not(.body--dark) { --m-header-bg:linear-gradient(#fff, #eee); --q-primary:#c00 !important; }\n" +
            "html body.body--dark { --m-link:var(--m-accent-dark-link, #9cf); --m-panel-bg:#101010; --q-dark:#101010 !important; }\n");
        moqui.applyPreference("THEME_COLOR_OVERRIDES", "not json");
        assert.equal(realGet("m-scheme-colors"), null);
        // a shape token such as the selected rows' background is a token like the colors
        moqui.applyPreference("THEME_COLOR_OVERRIDES", JSON.stringify({ "selection-bg": { light: "linear-gradient(90deg, #e40303, #24408e)" } }));
        assert.equal(realGet("m-scheme-colors").textContent,
            "html body:not(.body--dark) { --m-selection-bg:linear-gradient(90deg, #e40303, #24408e); }\n");
        moqui.applyPreference("THEME_COLOR_OVERRIDES", "");
        // what the policy locks: no control, and a locked value is neither applied nor kept
        assert.ok(!moqui.appearanceAllowed("THEME_PRIMARY_COLOR") && !moqui.appearanceAllowed("THEME_PRIMARY_COLOR_DARK"));
        moqui.applyPreference("THEME_PRIMARY_COLOR", "#c00");
        assert.equal(qvt.config.preferences.THEME_PRIMARY_COLOR, undefined);
        assert.ok(!(realGet("m-accent") && realGet("m-accent").textContent.includes("#c00")));
        assert.ok(moqui.appearanceAllowed("THEME_COLOR_SCHEME") && moqui.appearanceAllowed("QUASAR_DARK"));
        assert.match(qvt.components["m-qapps-root"].template, /v-if="appearanceMenuAllowed\(\)" id="m-account-appearance"/);
        assert.match(qvt.components["m-appearance-dialog"].template, /v-if="allowed\('QUASAR_DARK'\)"/);
    } finally {
        qvt.config = savedConfig;
        document.createElement = realCreate;
        document.head.appendChild = realAppend;
        document.getElementById = realGet;
        document.documentElement.style.removeProperty("--m-font-body");
        ["m-accent", "m-scheme-colors"].forEach((id) => { const style = realGet(id); if (style) style.remove(); });
    }
});

test("the Appearance dialog's Terminal keys: the shell data's scheme, saved as TUI_KEYS, and a theme may lock it", () => {
    const savedConfig = qvt.config;
    const dialog = qvt.components["m-appearance-dialog"];
    const posts = [];
    const vm = { version: 0, $root: { shellData: { tui: { keyScheme: null } }, setPreference(key, value) { posts.push([key, value]); } } };
    const scheme = () => dialog.computed.terminalKeys.call(vm);
    try {
        assert.match(dialog.template, /v-if="allowed\('TUI_KEYS'\)" id="m-appearance-terminal-keys"/);
        assert.equal(scheme(), "modern", "no choice and no theme scheme: Modern");
        vm.$root.shellData.tui.keyScheme = "classic";
        assert.equal(scheme(), "classic");
        dialog.methods.setTerminalKeys.call(vm, "modern");
        assert.deepEqual(posts, [["TUI_KEYS", "modern"]]);
        assert.equal(scheme(), "modern");
        qvt.config = { appearance: { policy: { lockedKeys: ["TUI_KEYS"] } } };
        assert.ok(!moqui.appearanceAllowed("TUI_KEYS"));
    } finally {
        qvt.config = savedConfig;
    }
});

test("the account menu's Theme: shown for two themes the policy leaves open; a pick is posted and the page reloads, the current one does nothing", async () => {
    const savedConfig = qvt.config, savedRequest = moqui.request, savedReload = moqui.reloadPage;
    const methods = qvt.rootOptions({ basePath: "/apps", linkBasePath: "/qapps", appRootPath: "" }).methods;
    const vm = { userId: "john", appRootPath: "", moquiSessionToken: "tok" };
    Object.keys(methods).forEach((key) => { vm[key] = methods[key].bind(vm); });
    const posts = [];
    let reloads = 0;
    moqui.request = (url, options) => { posts.push([url, options.params]); return Promise.resolve({ status: 200 }); };
    moqui.reloadPage = () => { reloads++; };
    const themes = [{ id: "DEFAULT_QUASAR", description: "Default" }, { id: "GREEN_SCREEN_QUASAR", description: "Green Screen" }];
    try {
        assert.match(qvt.components["m-qapps-root"].template, /v-if="themeMenuAllowed\(\)" id="m-account-theme"/);
        qvt.config = { appearance: { screenThemeId: "DEFAULT_QUASAR", themes: themes.slice(0, 1), policy: {} } };
        assert.ok(!vm.themeMenuAllowed(), "one theme: nothing to choose");
        qvt.config = { appearance: { screenThemeId: "DEFAULT_QUASAR", themes, policy: { theme: false } } };
        assert.ok(!vm.themeMenuAllowed(), "the policy locks the choice");
        qvt.config = { appearance: { screenThemeId: "DEFAULT_QUASAR", themes, policy: { appearance: false } } };
        assert.ok(!vm.themeMenuAllowed(), "the policy locks all of the appearance");
        qvt.config = { appearance: { screenThemeId: "DEFAULT_QUASAR", themes, policy: {} } };
        assert.ok(vm.themeMenuAllowed());
        assert.ok(!methods.themeMenuAllowed.call(Object.assign({}, vm, { userId: "" })), "no user");
        assert.deepEqual(vm.appearanceThemes().map((theme) => theme.id), ["DEFAULT_QUASAR", "GREEN_SCREEN_QUASAR"]);
        assert.equal(vm.currentThemeId(), "DEFAULT_QUASAR");
        vm.setScreenTheme("DEFAULT_QUASAR");
        assert.equal(posts.length, 0, "the current theme");
        vm.setScreenTheme("GREEN_SCREEN_QUASAR");
        await Promise.resolve();
        await Promise.resolve();
        assert.deepEqual(posts, [["/apps/setScreenTheme", { moquiSessionToken: "tok", screenThemeId: "GREEN_SCREEN_QUASAR" }]]);
        assert.equal(reloads, 1);
    } finally {
        qvt.config = savedConfig;
        moqui.request = savedRequest;
        moqui.reloadPage = savedReload;
    }
});

// The drawer's rows (moqui.drawerRows) from the menu data: the apps root without a row, the open app's top-level screens one
// level below the apps, a level more for each deeper screen, the saved finds of the last screen, and one current row.
const appsRoot = (activeName) => ({ name: "apps", title: "Applications", path: "/apps", subscreens: [
    { name: "Hub", title: "Hub", path: "/apps/Hub", pathWithParams: "/apps/Hub", image: "sym_o_hub", imageType: "icon", active: activeName === "Hub" },
    { name: "Orders", title: "Orders", path: "/apps/Orders", pathWithParams: "/apps/Orders", active: activeName === "Orders" }] });
const hubApp = (activeName) => ({ name: "Hub", title: "Hub", path: "/apps/Hub", pathWithParams: "/apps/Hub", image: "sym_o_hub", imageType: "icon",
    subscreens: [{ name: "Home", title: "Home", path: "/apps/Hub/Home", pathWithParams: "/apps/Hub/Home", active: activeName === "Home" },
        { name: "Tasks", title: "Tasks", path: "/apps/Hub/Tasks", pathWithParams: "/apps/Hub/Tasks", active: activeName === "Tasks" },
        { name: "Admin", title: "Admin", path: "/apps/Hub/Admin", disableLink: true }] });
const brief = (rows) => rows.map((row) => [row.kind, row.level, row.title, row.onPath, row.current, row.inApp]);

test("the drawer keeps the app heading in view unless the current row is deep in a long menu", () => {
    const container = { scrollTop: 100, clientHeight: 400, getBoundingClientRect: () => ({ top: 50 }) };
    const row = (top) => ({ getBoundingClientRect: () => ({ top: 50 + top - container.scrollTop }) });
    const show = (current) => {
        const list = { closest: () => container, querySelector: (selector) => selector === ".m-drawer-current" ? row(current) : row(300) };
        qvt.components["m-menu-drawer"].watch.currentKey.handler.call({ $el: list, $nextTick: (fn) => fn() });
    };
    show(390);
    assert.equal(container.scrollTop, 300);
    show(900);
    assert.equal(container.scrollTop, 700);
});

test("the drawer keeps the caption of the open app's suite in view as it keeps the app's heading", () => {
    const container = { scrollTop: 0, clientHeight: 400, getBoundingClientRect: () => ({ top: 50 }) };
    const row = (top, names, before) => ({ previousElementSibling: before || null, classList: { contains: (name) => names.includes(name) },
        getBoundingClientRect: () => ({ top: 50 + top - container.scrollTop }) });
    const show = (app, current) => {
        const list = { closest: () => container, querySelector: (selector) => selector === ".m-drawer-current" ? row(current, []) : app };
        qvt.components["m-menu-drawer"].watch.currentKey.handler.call({ $el: list, $nextTick: (fn) => fn() });
        return container.scrollTop;
    };
    const caption = row(200, ["m-drawer-suite"]);
    const open = row(300, ["m-drawer-inset"], row(240, ["m-drawer-inset"], caption));
    assert.equal(show(open, 390), 200);
    assert.equal(show(open, 900), 700, "far below its caption");
    assert.equal(show(row(300, [], row(240, ["m-drawer-inset"], caption)), 390), 300, "an app of no suite");
});

test("the drawer lists the apps without the apps root, and nothing is open or current on the app list", () => {
    assert.deepEqual(brief(moqui.drawerRows([appsRoot("")])), [["app", 0, "Hub", false, false, false], ["app", 0, "Orders", false, false, false]]);
    assert.deepEqual(moqui.drawerRows([]), []);
    assert.deepEqual(moqui.drawerRows(null), []);
});

test("the open app's top-level screens are one level below the app, inside the app, and the app is current at its root", () => {
    const rows = moqui.drawerRows([appsRoot("Hub"), hubApp("")]);
    assert.deepEqual(brief(rows), [["app", 0, "Hub", true, true, true], ["screen", 1, "Home", false, false, true],
        ["screen", 1, "Tasks", false, false, true], ["screen", 1, "Admin", false, false, true], ["app", 0, "Orders", false, false, false]]);
    assert.equal(rows[0].image, "sym_o_hub");
    assert.equal(rows[1].to, "/apps/Hub/Home");
    // a disabled link has no target
    assert.equal(rows[3].to, "");
});

test("a deeper path is a level more for each screen, the last one current, a screen with no subscreens shows its child", () => {
    const tasks = { name: "Tasks", title: "Tasks", path: "/apps/Hub/Tasks", pathWithParams: "/apps/Hub/Tasks",
        subscreens: [{ name: "Open", title: "Open", path: "/apps/Hub/Tasks/Open", active: true }, { name: "Done", title: "Done", path: "/apps/Hub/Tasks/Done" }] };
    // Open has no subscreens and is not the last: its child, Task, is shown under it
    const open = { name: "Open", title: "Open", path: "/apps/Hub/Tasks/Open", pathWithParams: "/apps/Hub/Tasks/Open" };
    const task = { name: "Task", title: "Task T1", path: "/apps/Hub/Tasks/Open/Task", pathWithParams: "/apps/Hub/Tasks/Open/Task?taskId=T1" };
    const rows = moqui.drawerRows([appsRoot("Hub"), hubApp("Tasks"), tasks, open, task]);
    assert.deepEqual(brief(rows), [["app", 0, "Hub", true, false, true], ["screen", 1, "Home", false, false, true],
        ["screen", 1, "Tasks", true, false, true], ["screen", 2, "Open", true, false, true], ["screen", 3, "Task T1", true, true, true],
        ["screen", 2, "Done", false, false, true], ["screen", 1, "Admin", false, false, true], ["app", 0, "Orders", false, false, false]]);
    assert.equal(rows[4].to, "/apps/Hub/Tasks/Open/Task?taskId=T1");
    assert.equal(new Set(rows.map((row) => row.key)).size, rows.length);
});

test("a menu group is the caption of the first row of each run of siblings that share it", () => {
    const item = (name, group) => ({ name, title: name, path: "/apps/Hub/" + name, pathWithParams: "/apps/Hub/" + name, group });
    const app = { name: "Hub", title: "Hub", path: "/apps/Hub", pathWithParams: "/apps/Hub",
        subscreens: [item("Home"), item("Caches", "Server"), item("Threads", "Server"), item("Users", "Security"), item("Print"), item("Jobs", "Server")] };
    const rows = moqui.drawerRows([appsRoot("Hub"), app]);
    assert.deepEqual(rows.map((row) => [row.title, row.caption || ""]), [["Hub", ""], ["Home", ""], ["Caches", "Server"], ["Threads", ""],
        ["Users", "Security"], ["Print", ""], ["Jobs", "Server"], ["Orders", ""]]);
    // the open screen's own subscreens are between two rows of one group: the second is still not the first of its run
    const caches = Object.assign(item("Caches", "Server"), { subscreens: [item("Entries", "Detail")] });
    app.subscreens[1].active = true;
    const deeper = moqui.drawerRows([appsRoot("Hub"), app, caches]);
    assert.deepEqual(deeper.map((row) => [row.level, row.title, row.caption || ""]).slice(2, 5), [[1, "Caches", "Server"], [2, "Entries", "Detail"],
        [1, "Threads", ""]]);
    // a menu with no group has no caption
    assert.ok(moqui.drawerRows([appsRoot("Hub"), hubApp("")]).every((row) => !row.caption));
});

test("the apps of a suite are set in under its caption with all below them, and an app of no suite is not", () => {
    const app = (name, group, active) => ({ name, title: name, path: "/apps/" + name, pathWithParams: "/apps/" + name, group, active });
    const root = { name: "apps", title: "Applications", path: "/apps", subscreens: [app("Today", "Home"), app("Hub", "Business", true),
        app("Sales", "Business"), app("Gallery")] };
    const open = Object.assign(hubApp(""), { group: "Business" });
    open.subscreens[1].group = "Work";
    const rows = moqui.drawerRows([root, open]);
    const { rowStyle, captionStyle, captionClass } = qvt.components["m-menu-drawer"].methods;
    const at = (mini) => rows.map((row) => (rowStyle.call({ mini }, row) || {}).paddingLeft || "");
    assert.deepEqual(rows.map((row) => [row.title, row.caption || "", !!row.inset]), [["Today", "Home", true], ["Hub", "Business", true],
        ["Home", "", true], ["Tasks", "Work", true], ["Admin", "", true], ["Sales", "", true], ["Gallery", "", false]]);
    assert.deepEqual(at(false), ["20px", "20px", "32px", "32px", "32px", "20px", "8px"]);
    // the rail has no captions, and so nothing is set in there
    assert.deepEqual(at(true), ["", "", "8px", "8px", "8px", "", ""]);
    // a suite's caption is at the edge and no part of the open app; one in the app is as its rows
    const captions = rows.filter((row) => row.caption).map((row) => [captionStyle.call({ mini: false, rowStyle }, row).paddingLeft, captionClass(row)]);
    assert.deepEqual(captions, [["8px", "m-drawer-suite"], ["8px", "m-drawer-suite"], ["32px", { "m-drawer-in-app": true }]]);
    assert.ok(moqui.drawerRows([appsRoot("Hub"), hubApp("")]).every((row) => !row.inset));
});

test("a screen whose active child is its own list (same title) shows the list in its place, one level up", () => {
    const app = { name: "Hub", title: "Hub", path: "/apps/Hub", pathWithParams: "/apps/Hub",
        subscreens: [{ name: "WorkItems", title: "Work items", path: "/apps/Hub/WorkItems", pathWithParams: "/apps/Hub/WorkItems", active: true },
            { name: "Backlog", title: "Backlog", path: "/apps/Hub/Backlog", pathWithParams: "/apps/Hub/Backlog" }] };
    const screen = { name: "WorkItems", title: "Work items", path: "/apps/Hub/WorkItems", pathWithParams: "/apps/Hub/WorkItems",
        subscreens: [{ name: "List", title: "Work items", path: "/apps/Hub/WorkItems/List", pathWithParams: "/apps/Hub/WorkItems/List", active: true }] };
    const list = { name: "List", title: "Work items", path: "/apps/Hub/WorkItems/List", pathWithParams: "/apps/Hub/WorkItems/List",
        savedFinds: [{ name: "F1", title: "Mine", path: "/apps/Hub/WorkItems/List", pathWithParams: "/apps/Hub/WorkItems/List?formListFindId=F1", active: true },
            { name: "F2", title: "Late", path: "/apps/Hub/WorkItems/List", pathWithParams: "/apps/Hub/WorkItems/List?formListFindId=F2" }] };
    const rows = moqui.drawerRows([appsRoot("Hub"), app, screen, list]);
    assert.deepEqual(brief(rows), [["app", 0, "Hub", true, false, true], ["screen", 1, "Work items", true, false, true],
        ["find", 2, "Mine", false, true, true], ["find", 2, "Late", false, false, true], ["screen", 1, "Backlog", false, false, true],
        ["app", 0, "Orders", false, false, false]]);
});

test("the same-title list gives way wherever it is among its siblings, they come up with it, and an app keeps its row", () => {
    const app = { name: "Hub", title: "Hub", path: "/apps/Hub", pathWithParams: "/apps/Hub",
        subscreens: [{ name: "WorkItems", title: "Work items", path: "/apps/Hub/WorkItems", pathWithParams: "/apps/Hub/WorkItems", active: true }] };
    const screen = { name: "WorkItems", title: "Work items", path: "/apps/Hub/WorkItems", pathWithParams: "/apps/Hub/WorkItems",
        subscreens: [{ name: "Board", title: "Board", path: "/apps/Hub/WorkItems/Board", pathWithParams: "/apps/Hub/WorkItems/Board" },
            { name: "List", title: "Work items", path: "/apps/Hub/WorkItems/List", pathWithParams: "/apps/Hub/WorkItems/List", active: true }] };
    const list = { name: "List", title: "Work items", path: "/apps/Hub/WorkItems/List", pathWithParams: "/apps/Hub/WorkItems/List" };
    assert.deepEqual(brief(moqui.drawerRows([appsRoot("Hub"), app, screen, list])), [["app", 0, "Hub", true, false, true],
        ["screen", 1, "Board", false, false, true], ["screen", 1, "Work items", true, true, true], ["app", 0, "Orders", false, false, false]]);
    // an app whose open screen has the app's title keeps the app row
    const hub = { name: "Hub", title: "Hub", path: "/apps/Hub/Hub", pathWithParams: "/apps/Hub/Hub" };
    const hubOnly = { name: "Hub", title: "Hub", path: "/apps/Hub", pathWithParams: "/apps/Hub", subscreens: [Object.assign({ active: true }, hub)] };
    assert.deepEqual(brief(moqui.drawerRows([appsRoot("Hub"), hubOnly, hub])), [["app", 0, "Hub", true, false, true],
        ["screen", 1, "Hub", true, true, true], ["app", 0, "Orders", false, false, false]]);
});

test("the last screen's saved finds are its children, and an active one is current in place of the screen", () => {
    const finds = (active) => ({ name: "Tasks", title: "Tasks", path: "/apps/Hub/Tasks", pathWithParams: "/apps/Hub/Tasks", savedFinds: [
        { name: "F1", title: "Mine", path: "/apps/Hub/Tasks", pathWithParams: "/apps/Hub/Tasks?formListFindId=F1", active: active },
        { name: "F2", title: "Late", path: "/apps/Hub/Tasks", pathWithParams: "/apps/Hub/Tasks?formListFindId=F2" }] });
    let rows = moqui.drawerRows([appsRoot("Hub"), hubApp("Tasks"), finds(false)]);
    assert.deepEqual(brief(rows).slice(2, 5), [["screen", 1, "Tasks", true, true, true], ["find", 2, "Mine", false, false, true],
        ["find", 2, "Late", false, false, true]]);
    rows = moqui.drawerRows([appsRoot("Hub"), hubApp("Tasks"), finds(true)]);
    assert.deepEqual(brief(rows).slice(2, 4), [["screen", 1, "Tasks", true, false, true], ["find", 2, "Mine", false, true, true]]);
    assert.equal(rows[3].to, "/apps/Hub/Tasks?formListFindId=F1");
    assert.notEqual(rows[3].key, rows[4].key);
});

test("the rail shows the drawer's rows three levels deep, without captions, a hidden current row marked on its path", () => {
    const tasks = { name: "Tasks", title: "Tasks", path: "/apps/Hub/Tasks", pathWithParams: "/apps/Hub/Tasks", group: "Work",
        subscreens: [{ name: "Open", title: "Open", path: "/apps/Hub/Tasks/Open", active: true }, { name: "Done", title: "Done", path: "/apps/Hub/Tasks/Done" }] };
    const open = { name: "Open", title: "Open", path: "/apps/Hub/Tasks/Open", pathWithParams: "/apps/Hub/Tasks/Open" };
    const task = { name: "Task", title: "Task T1", path: "/apps/Hub/Tasks/Open/Task", pathWithParams: "/apps/Hub/Tasks/Open/Task?taskId=T1" };
    const hub = hubApp("Tasks");
    hub.subscreens[1].group = "Work";
    const rows = moqui.drawerRows([appsRoot("Hub"), hub, tasks, open, task]);
    assert.ok(rows.some((row) => row.caption));
    const mini = moqui.drawerMiniRows(rows);
    assert.deepEqual(brief(mini), [["app", 0, "Hub", true, false, true], ["screen", 1, "Home", false, false, true],
        ["screen", 1, "Tasks", true, false, true], ["screen", 2, "Open", true, true, true], ["screen", 2, "Done", false, false, true],
        ["screen", 1, "Admin", false, false, true], ["app", 0, "Orders", false, false, false]]);
    assert.ok(mini.every((row) => !row.caption));
    // the drawer's own rows are left as they were
    assert.ok(rows.find((row) => row.title === "Task T1").current && !rows.find((row) => row.title === "Open").current);
    // a current row the rail shows is the one marked; on the app list only the apps
    assert.deepEqual(brief(moqui.drawerMiniRows(moqui.drawerRows([appsRoot("Hub"), hubApp("Tasks"), tasks, open]))).filter((row) => row[4]),
        [["screen", 2, "Open", true, true, true]]);
    assert.deepEqual(moqui.drawerMiniRows(moqui.drawerRows([appsRoot("")])).map((row) => row.kind), ["app", "app"]);
    assert.deepEqual(moqui.drawerMiniRows(null), []);
});

test("a drag of the drawer's border sets its width within the limits, and under the snap width makes it the rail", () => {
    const sizes = moqui.drawerSizes;
    assert.deepEqual(moqui.drawerResize({ x: sizes.snap - 1, viewport: 1600 }), { mini: true });
    assert.deepEqual(moqui.drawerResize({ x: 20, viewport: 1600 }), { mini: true });
    // between the snap width and the least width it holds at the least
    assert.deepEqual(moqui.drawerResize({ x: sizes.snap, viewport: 1600 }), { mini: false, width: sizes.min });
    assert.deepEqual(moqui.drawerResize({ x: 300.4, viewport: 1600 }), { mini: false, width: 300 });
    assert.deepEqual(moqui.drawerResize({ x: 2000, viewport: 1600 }), { mini: false, width: sizes.max });
    // at most half a narrow window, never under the least
    assert.deepEqual(moqui.drawerResize({ x: 900, viewport: 800 }), { mini: false, width: 400 });
    assert.equal(moqui.drawerWidth(900, 300), sizes.min);
    // the saved width: none is the default, one out of the limits is brought in
    assert.equal(moqui.drawerWidth(0), sizes.width);
    assert.equal(moqui.drawerWidth("abc", 1600), sizes.width);
    assert.equal(moqui.drawerWidth("320", 1600), 320);
    assert.equal(moqui.drawerWidth(90, 1600), sizes.min);
});

test("the drawer at the right has limits of its own: two thirds of the window at most, which leaves it its default from 600 px", () => {
    const sizes = moqui.traySizes;
    const width = (saved, viewport) => moqui.drawerWidth(saved, viewport, sizes);
    assert.deepEqual([width(0, 1600), width(560, 1600), width(100, 1600), width(5000, 1600)], [400, 560, 360, 720]);
    assert.equal(width(0, 600), 400);
    assert.equal(width(720, 900), 600);
    assert.equal(width(560), 560, "a saved width before the window is known");
    // the user's preference, at a load and when it is set
    const vm = makeRoot({ trayWidth: 520 });
    assert.deepEqual([vm.trayWidth, makeRoot({}).trayWidth], [520, 400]);
    moqui.preferenceAppliers.QUASAR_TRAY_WIDTH("640", vm);
    assert.equal(vm.trayWidth, 640);
});

test("a menu whose root has no subscreens starts with the root as its app", () => {
    assert.deepEqual(brief(moqui.drawerRows([{ name: "Hub", title: "Hub", path: "/apps/Hub" }])), [["app", 0, "Hub", true, true, true]]);
    const rows = moqui.drawerRows([{ name: "Hub", title: "Hub", path: "/apps/Hub" }, { name: "Home", title: "Home", path: "/apps/Hub/Home" }]);
    assert.deepEqual(brief(rows), [["app", 0, "Hub", true, false, true], ["screen", 1, "Home", true, true, true]]);
});

test("a handheld screen's density comes from the deepest screen of the path that sets one, and wins over compact", () => {
    assert.equal(moqui.screenDensity([{ name: "apps" }, { name: "Warehouse", density: "handheld" }, { name: "Move" }]), "handheld");
    assert.equal(moqui.screenDensity([{ name: "apps" }, { name: "Warehouse" }]), "");
    assert.equal(moqui.screenDensity(null), "");
    const body = document.body;
    moqui.applyPreference("SHELL_DENSITY", "compact");
    assert.ok(body.classList.contains("m-density-compact"));
    moqui.setScreenDensity("handheld");
    assert.ok(body.classList.contains("m-density-handheld"));
    assert.ok(!body.classList.contains("m-density-compact"), "the screen's density wins over the preference");
    moqui.applyPreference("SHELL_DENSITY", "compact");
    assert.ok(!body.classList.contains("m-density-compact"), "still while the handheld screen is shown");
    moqui.setScreenDensity("");
    assert.ok(!body.classList.contains("m-density-handheld"));
    assert.ok(body.classList.contains("m-density-compact"), "leaving it puts the preference back");
    moqui.applyPreference("SHELL_DENSITY", null);
    assert.ok(!body.classList.contains("m-density-compact"));
});

test("a scan's outcome is none, one or many matches; a match needs an id", () => {
    assert.equal(qvt.scanOutcome(null).kind, "none");
    assert.equal(qvt.scanOutcome({ matches: [{ identityType: "asset" }] }).kind, "none");
    const one = qvt.scanOutcome({ matches: [{ identityType: "asset", id: "A1" }, { label: "no id" }] });
    assert.equal(one.kind, "one");
    assert.equal(one.match.id, "A1");
    const many = qvt.scanOutcome({ matches: [{ id: "A1" }, { id: "LOT1" }] });
    assert.equal(many.kind, "many");
    assert.equal(many.matches.length, 2);
    assert.equal(qvt.scanMatchText({ id: "A1", label: "Asset 1", detail: "Bin 7" }), "Asset 1 · Bin 7");
    assert.equal(qvt.scanMatchText({ id: "A1" }), "A1");
});

test("the same text within two seconds is the same scan intent; other text or later is a new one", () => {
    let next = 0;
    const makeId = () => "S" + (++next);
    const first = qvt.scanIntent(null, "A1", 1000, makeId);
    assert.deepEqual(first, { text: "A1", id: "S1", time: 1000, repeat: false });
    const twice = qvt.scanIntent(first, "A1", 2500, makeId);
    assert.deepEqual(twice, { text: "A1", id: "S1", time: 1000, repeat: true }, "the window is from the first scan");
    assert.equal(qvt.scanIntent(twice, "A1", 3100, makeId).id, "S2", "a repeat does not slide the window");
    assert.equal(qvt.scanIntent(twice, "B2", 2600, makeId).id, "S3", "other text is a new intent");
    assert.ok(qvt.scanId() !== qvt.scanId());
});

test("a random id is a version 4 UUID, from getRandomValues where randomUUID is missing (an insecure origin)", () => {
    const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
    assert.match(moqui.randomId(), uuid);
    Object.defineProperty(crypto, "randomUUID", { value: undefined, configurable: true });
    try {
        const one = moqui.randomId();
        assert.match(one, uuid);
        assert.notEqual(one, moqui.randomId());
    } finally {
        delete crypto.randomUUID;
    }
    assert.equal(typeof crypto.randomUUID, "function", "randomUUID is back");
});

// m-scan-input's methods over a stand-in for the component and its form
const scanVm = (extra) => {
    const methods = qvt.components["m-scan-input"].methods;
    const vm = Object.assign({ text: "", loading: false, message: "", messageType: "", matches: [], chooser: false, pending: null, done: null,
        last: null, firstKey: 0, parsed: null, name: "assetId", scanIdField: "scanId", confirm: false, autoSubmit: false, emitted: [],
        mForm: { fields: { assetId: "OLD", assetId_type: "asset", assetId_scanText: "OLD", scanId: "S0" } },
        $emit(name, value) { this.emitted.push([name, value]); }, $nextTick(fn) { fn(); }, $refs: {} }, extra);
    Object.keys(methods).forEach((key) => { vm[key] = methods[key].bind(vm); });
    return vm;
};

test("a new scan clears the last one's fields; a late answer for a replaced intent is dropped", () => {
    const vm = scanVm({ resolveUrl: "/scanResolve", resolveParameters: {} });
    const answers = [];
    const savedRequest = moqui.request;
    moqui.request = () => new Promise((resolve) => answers.push(resolve));
    try {
        vm.resolve("A1");
        assert.deepEqual(vm.mForm.fields, { assetId: "", assetId_type: "", assetId_scanText: "", scanId: "" });
        const first = vm.last;
        vm.resolve("B2");
        assert.notEqual(vm.last.id, first.id);
        assert.ok(!vm.isCurrent(first), "the A1 answer is late now");
        assert.ok(vm.isCurrent(vm.last));
    } finally {
        moqui.request = savedRequest;
    }
});

test("a confirm match waits with the focus in the field; Enter on its text confirms, a double scan says Already scanned", () => {
    const vm = scanVm({ confirm: true });
    const intent = { text: "B-01-07", id: "S7", time: Date.now(), repeat: false };
    vm.last = intent;
    vm.answered({ matches: [{ identityType: "location", id: "B-01-07" }] }, intent);
    assert.equal(vm.pending.match.id, "B-01-07");
    assert.equal(vm.mForm.fields.assetId, "OLD", "nothing is filled before Confirm");
    vm.text = "B-01-07";
    vm.onKey({ key: "Enter", preventDefault() {}, stopPropagation() {} });
    assert.equal(vm.pending, null);
    assert.equal(vm.mForm.fields.assetId, "B-01-07");
    assert.equal(vm.mForm.fields.scanId, "S7");
    assert.equal(vm.done, "S7");
    vm.resolve("B-01-07");
    assert.match(vm.message, /Already scanned B-01-07/);
    // the form's answer took the scan: a later submit carries no scan id
    vm.onFormAnswer({ ok: false, form: vm.mForm });
    assert.equal(vm.mForm.fields.scanId, "S7", "a refused answer keeps the scan for a retry");
    vm.onFormAnswer({ ok: true, form: vm.mForm });
    assert.equal(vm.mForm.fields.scanId, "");
    assert.equal(vm.mForm.fields.assetId, "");
});

test("after a save whose page is drawn in place the scans start again: the same text is a new scan, the first field is next; not while the next one is under way", () => {
    const form = { fields: {} };
    const taken = (text, id) => scanVm({ mForm: form, last: { text, id, time: Date.now(), repeat: false }, done: id, text });
    const scans = [taken("A1", "S1"), taken("B2", "S2")];
    const other = scanVm({ last: { text: "C3", id: "S3", time: Date.now(), repeat: false }, done: "S3" });
    [...scans, other].forEach((vm) => qvt.scanInputs.add(vm));
    try {
        assert.equal(qvt.scansTaken(form), true);
        assert.deepEqual(scans.map((vm) => [vm.text, vm.last, vm.done, vm.message]), [["", null, null, ""], ["", null, null, ""]]);
        assert.equal(other.done, "S3", "another form's scan is as it was");
        assert.equal(qvt.scansTaken(form), false, "nothing was scanned");
        // the next one is scanned before the page came
        Object.assign(scans[0], { last: { text: "A4", id: "S4", time: Date.now(), repeat: false }, done: null, text: "A4" });
        Object.assign(scans[1], { last: { text: "B2", id: "S5", time: Date.now(), repeat: false }, done: "S5", text: "" });
        assert.equal(qvt.scansTaken(form), false);
        assert.equal(scans[0].last.id, "S4");
        assert.equal(scans[1].last, null);
    } finally {
        [...scans, other].forEach((vm) => qvt.scanInputs.delete(vm));
    }
});

test("a scan that waits for the form's own submit sends what its field shows, typed and not entered too, and starts again once that is saved", () => {
    const form = { fields: {} };
    const vm = scanVm({ mForm: form, text: " 4006381333931 " });
    qvt.scanInputs.add(vm);
    try {
        assert.equal(vm.sends(), "4006381333931");
        assert.equal(qvt.scansTaken(form), true);
        assert.equal(vm.text, "");
        // another that is typed before the page came stays
        vm.text = "A1";
        vm.sends();
        vm.text = "B2";
        assert.equal(qvt.scansTaken(form), false);
        assert.equal(vm.text, "B2");
    } finally {
        qvt.scanInputs.delete(vm);
    }
});

test("once an option is chosen what was typed is searched for no more: the list does not open again, a waiting Tab goes on, one Escape is the field's", async () => {
    const { methods } = qvt.components["m-drop-down"];
    const makeDropDown = (extra) => {
        const vm = Object.assign({ name: "reason", serverSearch: true, serverDelay: 300, serverMinLength: 0, optionsUrl: "/reasons", optionsParameters: {}, fields: {}, lastSearch: null,
            curOptions: [], allOptions: [], modelValue: "", loading: false, valueField: "value", labelField: "label", emitted: [], $emit(name, value) { this.emitted.push([name, value]); } }, extra);
        Object.keys(methods).forEach((key) => { vm[key] = methods[key].bind(vm); });
        return vm;
    };
    const holder = document.createElement("div");
    const input = document.createElement("input");
    holder.appendChild(input);
    document.body.appendChild(holder);
    const vm = makeDropDown();
    vm.quick_ = qvt.quickEntry(holder, input, () => vm.loading);
    const asked = [];
    const savedRequest = moqui.request;
    moqui.request = () => new Promise((resolve) => asked.push(resolve));
    const search = (text) => { const out = []; vm.filterFn(text, () => out.push("open"), () => out.push("closed")); return out; };
    const press = (key) => { const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }); input.dispatchEvent(event); return event.defaultPrevented; };
    const tab = () => press("Tab");
    // the Escapes that the window hears, which close a dialog
    let escapes = 0;
    const onWindowKey = (event) => { if (event.key === "Escape") escapes += 1; };
    window.addEventListener("keydown", onWindowKey);
    try {
        input.focus();
        input.dispatchEvent(new Event("input"));
        const answered = search("rob");
        assert.equal(asked.length, 1);
        vm.handleInput("ROBOT_FAULT");
        // the q-select's own search, sent a moment after the last key
        assert.deepEqual(search(""), ["closed"]);
        assert.equal(asked.length, 1, "nothing is asked for");
        asked[0]({ json: [{ value: "OTHER", label: "Other" }] });
        await new Promise((done) => setTimeout(done, 0));
        assert.deepEqual(answered, ["closed"], "the answer of what was typed comes too late");
        assert.deepEqual(vm.emitted, [["update:modelValue", "ROBOT_FAULT"]], "the option chosen stays");
        press("Escape");
        assert.equal(escapes, 0, "an Escape after the choice does not close the dialog of the field");
        press("Escape");
        assert.equal(escapes, 1, "the next one does");
        vm.handleInput("ROBOT_FAULT");
        assert.equal(tab(), false, "a Tab is the browser's own at once");
        // typed again, it waits for the options as before
        input.dispatchEvent(new Event("input"));
        assert.equal(tab(), true);
    } finally {
        window.removeEventListener("keydown", onWindowKey);
        moqui.request = savedRequest;
        holder.remove();
    }
});

test("a Tab ends a scan only after a burst of keys", () => {
    assert.ok(qvt.scanEndsWithTab(12, 1000, 1200), "12 keys in 200 ms: a scanner");
    assert.ok(!qvt.scanEndsWithTab(12, 1000, 3000), "12 keys in 2 s: a person");
    assert.ok(!qvt.scanEndsWithTab(2, 1000, 1010), "too short to be a code");
    assert.ok(!qvt.scanEndsWithTab(12, 0, 1000), "no keys timed");
});

test("Back layers: the last shown layer closes first, a hidden one waits, one its close left open stays; then the root's history; Esc asks for layers only", () => {
    const back = moqui.back;
    const closed = [];
    const hidden = document.createElement("div");
    hidden.style.display = "none";
    document.body.appendChild(hidden);
    const offRoom = back.push(() => closed.push("room"));
    const offTray = back.push(() => closed.push("tray"), hidden);
    let paneOpen = true;
    let tries = 0;
    back.push(() => { closed.push("pane"); tries += 1; if (tries > 1) paneOpen = false; }, null, () => paneOpen);
    try {
        assert.equal(back.depth(), 2, "the layer in a hidden element is not counted");
        assert.ok(back.pop());
        assert.ok(back.pop(), "a close that left the pane open keeps its layer");
        assert.ok(back.pop());
        assert.deepEqual(closed, ["pane", "pane", "room"], "the hidden tray's layer waits");
        assert.equal(back.pop(), false, "nothing shown is open");
        back.base = () => true;
        assert.equal(back.pop(), true, "then the root's own history (the shell's)");
        assert.equal(back.pop({ base: false }), false, "Esc does not go back in the history");
        back.base = null;
        offRoom();
        offRoom();
    } finally {
        offTray();
        hidden.remove();
        back.base = null;
    }
    assert.equal(back.depth(), 0);
    // an open Quasar dialog or menu closes first, by the Esc it takes (a keydown and a keyup with key code 27, on the window)
    const keys = [];
    const note = (event) => keys.push(event.type + " " + event.keyCode);
    window.addEventListener("keydown", note);
    window.addEventListener("keyup", note);
    const menu = document.createElement("div");
    menu.className = "q-menu";
    document.body.appendChild(menu);
    const offLayer = back.push(() => closed.push("sheet"));
    try {
        assert.ok(back.popupOpen());
        assert.equal(back.pop({ popups: false, base: false }), true, "Esc leaves the popup to Quasar and closes a layer");
        assert.deepEqual(keys, []);
        assert.equal(back.pop(), true);
        assert.deepEqual(keys, ["keydown 27", "keyup 27"]);
        menu.className = "q-menu q-transition--fade-leave-active";
        assert.equal(back.popupOpen(), false, "a menu on its way out is not open");
    } finally {
        offLayer();
        menu.remove();
        window.removeEventListener("keydown", note);
        window.removeEventListener("keyup", note);
    }
    // track: a component's state that opens a layer (watched), off when it closes another way or the component goes
    const watchers = [];
    const vm = { $el: null, $watch(get, cb, opts) {
        const watcher = { get, cb, last: get() };
        watchers.push(watcher);
        if (opts && opts.immediate) cb(watcher.last);
        return () => watchers.splice(watchers.indexOf(watcher), 1);
    } };
    const tick = () => watchers.forEach((watcher) => { const value = watcher.get(); if (value !== watcher.last) { watcher.last = value; watcher.cb(value); } });
    let open = false;
    const stop = back.track(vm, () => open, () => { open = false; tick(); });
    assert.equal(back.depth(), 0);
    open = true;
    tick();
    assert.equal(back.depth(), 1);
    assert.ok(back.pop());
    assert.equal(open, false);
    assert.equal(back.depth(), 0);
    open = true;
    tick();
    open = false;
    tick();
    assert.equal(back.depth(), 0, "closed another way, its layer is off");
    open = true;
    tick();
    stop();
    assert.equal(back.depth(), 0, "stopped (unmounted), its layer is off");
    assert.equal(watchers.length, 0);
});

test("a photo over its page is one entry of the history, after a reload too: Back closes it, or what is above it, and one opened by its address has none", async () => {
    const begun = window.location.href, path = window.location.pathname, confirm = moqui.confirmAction;
    const popped = () => new Promise((resolve) => window.addEventListener("popstate", () => setTimeout(resolve, 0), { once: true }));
    const go = async (act) => { const pop = popped(); act(); await pop; };
    const keyNow = () => window.location.pathname + "?" + window.location.search.slice(1);
    const page = (asked) => {
        const shell = { currentParameters: { year: "2026" }, currentLinkPath: path.replace(/\/$/, ""), key: keyNow(), rememberHistory() { shell.key = keyNow(); },
            get currentLinkUrl() { return shell.currentLinkPath + "?" + moqui.objToSearch(shell.currentParameters); } };
        const its = { id: null, loads: 0, answer: null };
        const show = (id) => { its.id = id; address.sync(); };
        const address = moqui.layerAddress({ shell, name: "photo", asked, layer: ".photo", params: () => ({ year: "2026" }), shown: () => its.id, close: () => show(null),
            open: async (id) => { if (its.answer) await its.answer; if (address.asks(id)) show(id); } });
        // as the shell does, which loads what the address says when it is another than it knows
        const onPop = () => { if (!moqui.layerAddress.popped() && shell.key !== keyNow()) its.loads++; };
        window.addEventListener("popstate", onPop);
        return { its, show, address, stop() { address.stop(); window.removeEventListener("popstate", onPop); } };
    };
    const photo = () => new URLSearchParams(window.location.search).get("photo");
    let one = page(null), dialog = null;
    const now = () => [one.its.id, photo(), one.its.loads];
    const onEscape = (event) => { if (event.key === "Escape" && dialog) { dialog.remove(); dialog = null; } };
    window.addEventListener("keydown", onEscape);
    try {
        const before = history.length;
        one.show("a");
        one.show("b");
        assert.equal(history.length, before + 1, "the ones that follow take the entry over");
        assert.equal(photo(), "b");
        await go(() => history.back());
        assert.deepEqual(now(), [null, null, 0], "Back closes it over the same page");
        await go(() => history.forward());
        assert.deepEqual(now(), ["b", "b", 0], "Forward opens it again");
        // a dialog above it: Back closes that one alone, and asks when something was typed in it
        const typed = () => {
            dialog = document.createElement("div");
            dialog.className = "q-dialog";
            dialog.innerHTML = '<div class="q-dialog__inner"><input></div>';
            document.body.appendChild(dialog);
            return dialog.querySelector("input");
        };
        const back = async () => { await go(() => history.back()); if (photo() !== "b") await popped(); };
        typed();
        await back();
        assert.deepEqual([...now(), dialog], ["b", "b", 0, null]);
        const asks = [];
        let isAgreed = false;
        moqui.confirmAction = async (message) => { asks.push(message); return isAgreed; };
        typed().dispatchEvent(new Event("input", { bubbles: true }));
        await back();
        assert.deepEqual([...now(), asks.length, !!dialog], ["b", "b", 0, 1, true], "what was typed stays until the person agrees");
        isAgreed = true;
        await back();
        assert.deepEqual([...now(), asks.length, !!dialog], ["b", "b", 0, 2, false]);
        // the page is loaded again with the photo open: closed by its own button its entry goes as well
        one.stop();
        one = page("b");
        await one.address.open("b");
        await go(() => one.show(null));
        assert.deepEqual([...now(), history.length], [null, null, 0, before + 1]);
        // Forward, and Back before the photo is there
        let come;
        one.its.answer = new Promise((resolve) => { come = resolve; });
        await go(() => history.forward());
        await go(() => history.back());
        come();
        await new Promise((resolve) => setTimeout(resolve, 0));
        assert.deepEqual(now(), [null, null, 0], "an answer that nothing asks for any more is dropped");
        one.stop();
        history.pushState(null, "", path + "?year=2026&photo=a");
        one = page("a");
        await one.address.open("a");
        const length = history.length;
        one.show("b");
        one.show(null);
        assert.deepEqual([photo(), history.length], [null, length], "no entry is added, and the page stays");
    } finally {
        one.stop();
        moqui.confirmAction = confirm;
        window.removeEventListener("keydown", onEscape);
        if (dialog) dialog.remove();
        history.replaceState(null, "", begun);
    }
});

test("Back layers: what is in front goes first; with the tray open only its layers close, and with none pop answers false (Esc then closes the tray); within keeps it to an element", () => {
    const back = moqui.back;
    const closed = [];
    const screen = document.createElement("div");
    const tray = document.createElement("div");
    tray.id = "m-tray";
    screen.textContent = "screen";
    tray.textContent = "tray";
    document.body.appendChild(screen);
    document.body.appendChild(tray);
    const offPane = back.push(() => closed.push("screen pane"), screen);
    const before = moqui.webrootVue;
    moqui.webrootVue = { trayOpen: true };
    try {
        assert.equal(back.front(), tray);
        assert.equal(back.pop({ popups: false, base: false }), false, "the tray has no layer: the screen's pane behind it stays");
        assert.deepEqual(closed, []);
        const offTrayRoom = back.push(() => closed.push("tray room"), tray);
        assert.ok(back.pop({ popups: false, base: false }));
        assert.deepEqual(closed, ["tray room"], "the tray's layer, though the screen's was pushed earlier");
        offTrayRoom();
        moqui.webrootVue.trayOpen = false;
        assert.equal(back.front(), null);
        const offOther = back.push(() => closed.push("other"));
        assert.equal(back.pop({ popups: false, base: false, within: screen }), true);
        assert.deepEqual(closed, ["tray room", "screen pane"], "within: the element's own layer, not the newer one outside it");
        offOther();
    } finally {
        moqui.webrootVue = before;
        offPane();
        screen.remove();
        tray.remove();
    }
    assert.equal(back.depth(), 0);
    // while a layer closes, closing is true (a link it follows is a step back in the shell's history)
    let during = null;
    back.push(() => { during = back.closing; });
    back.pop();
    assert.equal(during, true);
    assert.equal(back.closing, false);
});

// Round 2 (plans/archive/MR-Upgrade-Framework.md): peek's Open full starts a walk of the page's rows by their peek key, of the list with
// its in-place query (data-list-query) and the table's count and page; a page with a row of no key walks nothing. A keep-open
// dialog made again by the page's reload opens with no transition until it closes (reopened, m-dialog's instant).
test("peek's Open full walks the page's rows, and a reopened keep-open dialog shows with no transition", () => {
    const walk = moqui.recordWalk;
    const host = document.createElement("div");
    host.innerHTML = '<div class="m-list-views-list"><div role="grid" class="table q-table" data-count="40" data-page-index="1" data-page-size="2"' +
        ' data-list-query="orderByField=-orderId"></div></div>';
    document.body.appendChild(host);
    const root_ = { currentLinkUrl: "/qapps/app/Orders?statusId=Open", recordWalk: null, urls: [],
        getLinkPath: (url) => url.replace(/^\/apps/, "/qapps"), setUrl(url) { this.urls.push(url); } };
    const views = (rows, key) => ({ peek: { url: "/apps/app/Order", keyField: "orderId", parameters: { tab: "x" } }, peekKey: key, viewRows: rows,
        peekKeyOf: (row) => row.orderId, $el: host, $root: root_ });
    try {
        qvt.components["m-list-views"].methods.openFull.call(views([{ orderId: "O3" }, { orderId: "O4" }, { _moquiRowType: "total" }], "O4"));
        assert.deepEqual(root_.urls, ["/qapps/app/Order?tab=x&orderId=O4"]);
        assert.deepEqual([root_.recordWalk.list, root_.recordWalk.links, root_.recordWalk.at, root_.recordWalk.offset, root_.recordWalk.total],
            ["/qapps/app/Orders?statusId=Open&orderByField=-orderId", ["/qapps/app/Order?tab=x&orderId=O3", "/qapps/app/Order?tab=x&orderId=O4"], 1, 2, 40]);
        root_.recordWalk = null;
        qvt.components["m-list-views"].methods.openFull.call(views([{ orderId: "O3" }, { orderId: "" }, { orderId: "O5" }], "O5"));
        assert.equal(root_.recordWalk, null, "a row with no key: no walk of the whole page");
        // keep-open: the entry taken makes the dialog open with no transition, and closing it ends that
        const dialog = { id: "AddLineDialog", isShown: false, $root: { currentLinkUrl: "/qapps/app/Order" } };
        moqui.keepOpen.put("AddLineDialog", { partyId: "P1" }, "/qapps/app/Order");
        assert.equal(moqui.keepOpen.reopen(dialog), true);
        assert.deepEqual([dialog.isShown, dialog.reopened, dialog.keptValues], [true, true, { partyId: "P1" }]);
        moqui.keepOpen.close(dialog);
        assert.equal(dialog.reopened, false);
        assert.ok(qvt.components["m-dialog"].props.instant, "m-dialog takes instant");
    } finally {
        walk.save(null);
        host.remove();
    }
});

// v5.0.0-3.7.3 (docs/security/proofs/V3-Web-Frontend-Security.md): with the notice on, a click on a link to another site goes nowhere
// until the user says so, and one that is refused goes nowhere at all; a link of this site is followed as it is, and with the
// notice off, as shipped, every one is. It does not prove what a script opens by itself, or a page outside the client.
test("with the notice on, a link to another site asks before it is followed, however it is clicked", () => {
    const place = document.createElement("div");
    place.innerHTML = '<a id="out" href="https://other.example/a?b=1"><b>Out</b></a><a id="tab" href="//other.example:8443/" target="_blank">Tab</a>'
        + '<a id="host" href="https://erp.example/x">Host</a><a id="own" href="/qapps/x">Own</a><a id="here" href="#a">Here</a>'
        + '<a id="mail" href="mailto:pat@other.example">Mail</a><a id="data" class="m-assist-external-data" href="https://other.example/?q=1">Data</a>';
    document.body.append(place);
    // what the browser would follow, noted and stopped at the last
    const followed = [];
    const last = (event) => { if (!event.defaultPrevented) followed.push(event.target.closest("a").id); event.preventDefault(); };
    const opened = [];
    const asked = [];
    const kept = { open: window.open, config: moqui.config, vm: moqui.webrootVue };
    window.open = (...args) => { opened.push(args); };
    moqui.webrootVue = { $q: { dialog(options) {
        const on = {};
        const box = { onOk(then) { on.ok = then; return box; }, onDismiss(then) { on.dismiss = then; return box; } };
        asked.push({ options, answer(ok) { if (ok) on.ok(); on.dismiss(); } });
        return box;
    } } };
    const press = (selector, options) => place.querySelector(selector)
        .dispatchEvent(new MouseEvent((options && options.type) || "click", { bubbles: true, cancelable: true, ...options }));
    for (const type of ["click", "auxclick"]) {
        document.addEventListener(type, qvt.onOutsideClick, true);
        place.addEventListener(type, last);
    }
    try {
        moqui.config = { appHost: "erp.example" };
        press("#out b"); press("#tab");
        assert.deepEqual(followed.splice(0), ["out", "tab"], "off");
        moqui.config = { appHost: "erp.example", leaveNotice: true };
        ["#host", "#own", "#here", "#mail", "#data"].forEach((id) => press(id));
        assert.deepEqual([followed.splice(0), asked.length], [["host", "own", "here", "mail", "data"], 0]);
        press("#tab");
        press("#out b");
        assert.deepEqual([followed, opened, asked.length], [[], [], 1], "one question at a time");
        assert.ok(asked[0].options.message.includes("other.example:8443"));
        asked[0].answer(false);
        assert.deepEqual(opened, []);
        press("#out b", { ctrlKey: true });
        asked[1].answer(true);
        press("#out b", { type: "auxclick", button: 1 });
        asked[2].answer(true);
        press("#tab");
        asked[3].answer(true);
        assert.deepEqual(opened.map((args) => args.slice(0, 2)), [["https://other.example/a?b=1", "_blank"],
            ["https://other.example/a?b=1", "_blank"], [location.protocol + "//other.example:8443/", "_blank"]]);
        assert.ok(opened.every((args) => args[2] === "noopener,noreferrer"));
        press("#out b", { type: "auxclick", button: 2 });
        assert.deepEqual([followed.splice(0), asked.length], [["out"], 4], "the context menu");
    } finally {
        for (const type of ["click", "auxclick"]) document.removeEventListener(type, qvt.onOutsideClick, true);
        window.open = kept.open;
        moqui.config = kept.config;
        moqui.webrootVue = kept.vm;
        place.remove();
    }
});
