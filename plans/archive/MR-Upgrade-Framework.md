# MR Upgrade: the framework track

Status 2026-12-10: built. F1 to F5 and F7 (round 1, Dec 9), the fixes from Marble's record passes, round 2's loose
ends (the box memory by its screen, the record walk across pages, the terminal's shell chips and agent keys, the
cross-file key lint, home pins and recent records), the terminal fixes and the browser check's fixes of Marble's
validation, and round 3 (Dec 10: the palette's Recent from the server, `m-form-list`'s grid roles and selection, a
list's columns fitted to its width by priority, list text wrapping where it was cut). F6, F8 and F9 were in the
framework before. **Archived 2026-12-10**: what was left (a list with no header row and the shown-all state across
loads, a screen's own files' versions; the terminal's peek and palette walk) is in [Future-Plans](../Future-Plans.md#the-qvt-web-client).
Known limits, kept as they are and documented in `docs/ui/TUI.md` and `docs/ui/Qvt-Client.md`: under Caps Lock the
terminal cannot tell Caps Lock with a letter from Shift with it (a terminal sends both alike), so a bound capital wins and
a small letter's screen key does not act; a button menu's item key acts only while the menu is open (Quasar draws no
closed menu); an overlay menu over the agent's folded rows losing rows was never reproduced. The webroot client
suite's feature time (72.6 s on release, Dec 10, of a 53 s budget; master before round 2's browser fixes measured 69.0 s)
was raised to 73 s with the user's agreement. The Marble side, [MR-Upgrade](../../runtime/components/addon/mr-marble/plan/MR-Upgrade.md),
stays open for its tier C ports.

The framework needs of [Marble's upgrade](../../runtime/components/addon/mr-marble/plan/MR-Upgrade.md#57-framework-needs)
(§5.7, F1 to F9), as they are built in mr-moqui. Each section is one batch: its design, the files, the tests, and what
is left.

## F2 and F4

**F2: a key on an action (`shortcut`).** Built Dec 9, 2026 (batch `fw1`).

- **The attribute.** `shortcut` on `link`, `container-dialog`, `dynamic-dialog` and `submit` (XSD documented in
  `mr-xml-form.xsd` and `mr-xml-screen.xsd`). One printable character with no Ctrl or Alt; a capital is the letter with
  Shift. Fixed text, no `${}`. Modifiers were left out on purpose: a single key never fires in a text field in either
  client, and a Ctrl chord would fight the browser's and the terminal's own. The rule is in one place,
  `moqui_lib::shortcut` (`parse`, and `RESERVED`: the keys the clients keep, each with what it does).
- **Scope.** The screen; a dialog's keys while that dialog is open; a button menu's item while the menu is open (and in
  the terminal's F10). A shortcut in a form-list row is left out (every row would have it). The first of a key in a
  scope acts. A disabled action (a link or dialog under `disable-condition`) and a field `visible-when` hides have no
  key.
- **Precedence.** Everything else first. Browser: `moqui.keymap.handle` tries every registered binding (shell, app
  keymaps, screen and `.qvue` scopes), and only when none used the key or started a chord with it does it try the
  screen's keys (`keymap.screenBindings()`, scope `screen`); never in a text field. Terminal: after the overlays, Assist,
  numbering, the field, the list, the tree, the component and the keymap (a theme's rows included); a key the keymap
  binds never reaches a shortcut, so a shortcut cannot shadow a scheme key (Classic's F-keys, `j k e f s v`, Space).
- **Browser.** `ScreenQvt.js` and `ScreenQvtStatic.js` put `data-shortcut` and `aria-keyshortcuts` on the pressed
  element (the `m-link`/`a`, the submit `q-btn`) with an `m-kbd m-shortcut` hint inside it; `m-container-dialog` and
  `m-dynamic-dialog` take a `shortcut` prop and put both on their button. The keymap reads the DOM at each key
  (`keymap.screenDoc`, set by the shell): the elements in the last `.q-dialog`/`.q-menu`, else outside them, shown and
  enabled; a press is `el.click()`, so confirmations and disabled states are the element's. The `?` overlay lists them
  under "This screen" (`labels.keysScreen`), leaving out a key a binding takes. Plain html: `accesskey`.
- **Terminal.** `ScreenTui.js` sends `shortcut` on the link, dialog, dynamic dialog and submit nodes; `forms::Index`
  keeps `Shortcut { key, target, kind, label, scope, menu }`; `session/shortcuts.rs` presses one (focus, then follow,
  open or submit). Shown on the key line after Back (`h=Hold`, clickable), in F1 under "This screen", and first in F10
  with the key at the right (`MenuAct::Key`), where the key picks the entry; a button menu's items show and take their
  keys too.
- **Lint.** `moqui lint --screens` reports, as a warning, a shortcut that never acts: not one character, a reserved key,
  in a form-list row, or the second of a key in its scope (`crates/moqui-devkit/src/shortcut_lint.rs`).

**F4: the terminal reads the apps' `keymap` chords.**

- The host reads `providers.keymaps` of `/shellData` into `ShellInfo.keymap` (`ShellKey`: the key after `g`, label,
  url or `palette`/`quickCreate` action, app, scope). Only chords `g` + one key are the terminal's; other keys stay the
  browser's. A key is read as the browser reads it (a letter in either case is the letter; `shift+p` is `P`).
- Scope as in the browser: global (empty or `global`) everywhere, another while its app (the first name under `/apps`)
  is current; the app's own before a global one of the same key.
- `g` (the scheme's GoTo character) with chords for the app waits for the next key and lists them on the message line:
  the chord's key goes there; `/`, `g` or Enter opens the path prompt; another character opens it with the character
  typed; Esc leaves; a Ctrl/Alt/function key drops the wait and acts as usual. No chords: `g` opens the prompt as before.
  Modern's Ctrl+G always opens the prompt. The wait lasts 3 s, as its hint on the message line (which is not kept in
  Alt+M's history), and ends sooner on a click, a screen's load or an overlay opened or closed. F1 lists the chords.

**Files.** `crates/moqui-lib/src/shortcut.rs`; `crates/moqui-tui/src/{model,forms,link,keys,lib}.rs`,
`session/{mod,shell,mouse,shortcuts}.rs`, `ui/{draw,overlays}.rs`; `crates/moqui-host/src/tui.rs`;
`crates/moqui-devkit/src/{screen_lint,shortcut_lint}.rs`; `framework/template/screen/Screen{Support,Tui,Qvt,QvtStatic,Html}.js`;
the two XSDs; `webroot/screen/webroot/js/WebrootVue.qvt.js` (and its precompiled `WebrootVue.qvt.render.js`),
`css/WebrootVue.qvt.css`, `includes/QvtConfig.js`; docs `docs/ui/Qvt-Client.md` (Keys), `docs/ui/TUI.md` (Keys),
`docs/dev/Practices-App-Dev.md`.

**Tests.** `moqui-lib` `shortcut::tests` (2); `moqui-tui` `tests/keys.rs`
`a_shortcut_presses_its_action_and_never_a_key_of_the_scheme_or_a_field` and
`every_single_key_of_a_scheme_is_kept_from_the_screens` (every single key of either scheme is in `RESERVED`),
`tests/shell.rs` `the_apps_go_to_chords_go_to_their_screens_and_the_path_prompt_stays` (both schemes); `moqui-core`
`screen::tests::tui::a_shortcut_reaches_the_terminal_with_its_scope` and
`screen::tests::qvt::a_shortcut_marks_its_element_and_shows_its_key` (qvt and html, fixture
`script/testdata/screen/qvt/render/keys.xml`); `moqui-devkit` `shortcut_lint::tests`; `moqui-host`
`tui::tests::the_shell_data_brings_the_apps_go_to_chords`; the webroot client page test "a screen's key clicks its
element, last of all the keys, and only in the open dialog while one is open" (`WebrootVue.qvt.shell.page.js`).

**Left.**

- A shortcut on an item of a button menu acts in the browser only while the menu is open, since Quasar renders a closed
  menu's items nowhere; the terminal matches that (the item's key acts in the menu and in F10).
- (Round 2 closed: the lint across files, the agent's keys. Round 3: Marble's letters are assigned, MR-Upgrade §5.4.)

**Notes for F1 and F5.**

- F1 (read-only fields as label and value text under compact density): compact is the `m-density-compact` body class
  from `SHELL_DENSITY` (`moqui.applyDensity`, rules in `css/WebrootVue.qvt.css`), so the browser part can be CSS on the
  display widgets of a `form-single` under that class, or a macro change in `ScreenQvt.js`'s display rendering keyed on
  a field being display-only. The terminal lays out labels by `layout::LabelMode` (`Above`/`Beside`) and
  `label_column_width`; §5.6 asks for label beside value in columns of 40 or more.
- F5 (next and previous over the last find): `[` and `]` are already in `moqui_lib::shortcut::RESERVED`. The browser's
  `screenContext.filters` holds the current find's parameters per list and `selection.ids` the selected rows; the
  terminal keeps lists' rows in the session (`FormList.rows`, `row_link_target` for the row's open link) and its
  history in `nav::Nav`. A find's ordered ids would be kept when a row is opened from a list (both clients), and the
  record screen's `context` (`record-entity`, `record-id`) says where in them the user is.

## F1 and F5

**F1: read-only fields as label and value text under compact density.** Built Dec 9, 2026 (batch `fw2`).

- **What is read-only.** A form-single field whose widgets only show a value: `display`, `display-entity`, an anchor
  `link` (`showsOnly` in `TemplateSupport.js`; `ScreenQvtStatic.js` keeps a copy, since it builds its template where
  neither `T` nor `S` is bound). Its box gets the class `m-field-ro` and its widgets `compact-text` (`m-display`, the
  anchor's `m-field`), never in a `field-row-big` box; an id field's own value (`*Id`, no `text`, no currency) is `m-id`.
  A `label`, or a display beside a button, keeps its box and its row.
- **Browser.** `moqui.densityState.compact` (reactive, set by `moqui.applyDensity`) makes `m-display` and `m-field` with
  `compact-text` draw a `dl` of one `dt` (the label, muted, its `id` the value's plus `_label`) and one `dd` (the
  value, with the display's id) instead of the read-only `q-input`/`q-field`. CSS (`WebrootVue.qvt.css`, after the
  compact rules): a `fieldset` or `.form-single-field-group` with `m-field-ro` children is a grid of
  `repeat(auto-fill, minmax(22rem, 1fr))`, every other child spanning the row; `m-id` in the mono font; `Integer`,
  `Long`, `Double`, `BigDecimal` and `currency` values right aligned in tabular figures. Comfortable is unchanged; the
  switch is live. At 1440 px a header of ten read-only fields is four rows of three, about 100 px (it was ten boxes of
  56 px plus margins).
- **Plain html** already drew a display as its `<label>` and a `span.display`: unchanged.
- **Terminal.** The label mode was the canvas class (`xs`, under 80 columns: above). It is now the form's width: a form
  under 40 columns on an `xs` canvas puts labels above, one of 40 or more keeps label and value on a line
  (`layout::label_mode`, `LABEL_BESIDE_MIN`); from 80 columns nothing changed. The 72-column snapshots are the change.

**F5: next and previous record over the last find, on `[` and `]`.**

- **Nothing declared.** The list's rows and their links are already in both clients, so no screen changes. The walk is
  the links at the place of the one opened, in every row of the page shown, that go to the same screen, in the list's
  order; a link back to the list's own screen (a filter) starts none. The record shown is in the walk when its path is
  the link's (or a subscreen under it) and it has the link's parameters; `[`/`]` open the neighbour on the same subscreen.
- **The page only.** Past the first or last row of the page the list showed, a message says so ("the next page is on the
  list"); the other pages are not fetched. "n of m" counts the whole list from the page's count and index when every
  data row's link is kept; when fewer are (a column whose rows link an order or an invoice) it counts the links kept;
  fewer than two keep no walk (a page of path-segment links, `ViewWikiPage/<page>`, keeps none).
- **Dropped.** The walk keeps the list's url (path and parameters). A screen that is neither in the walk nor that list
  as it was (another screen, or the list filtered, sorted or paged) drops it: the shell's `currentLinkUrl` watcher
  (`recordWalk.stale`) and the terminal after each new leaf (`check_walk`). A sign-out clears it in the browser
  (`moqui.beforeLogoutHooks`); the terminal keeps it in memory only and drops it when a login is asked for.
- **Browser.** `moqui.recordWalk` (pure: `fromLink`, `where`, `target`, `text`, `load`, `save`). The shell keeps the walk
  from a capture-phase click on a `.tbody` link (no modifier) in `sessionStorage` (`moqui.recordWalk`, per tab); the
  header shows `#m-record-walk` (previous, `5 of 212`, next) after the breadcrumbs; `[` and `]` are global bindings
  (`recordPrevious`, `recordNext`) whose `when` is "the screen is in the walk", so they never fire elsewhere, in a text
  field, or before another binding (F2's order). The list tables carry `data-count`, `data-page-index` and
  `data-page-size` (`ScreenQvt.js`, only for a paginated list; `m-static-form-list`, `m-form-list`), and a total row
  `m-total-row`, which the walk leaves out. Labels in `QvtConfig.js` and `qvt.shellLabels`.
- **Terminal.** `session/walk.rs`: `follow_row_link` (Enter, Right, a click) keeps a `RecordWalk` of the page's
  `row_link_target`s; `Action::RecordPrev`/`RecordNext` (`record-prev`, `record-next`) on `[` and `]` in both schemes;
  the title line shows `5 of 212` before the counters and the key line `[ ]=Prev/Next` while the screen is in the walk.
- **No server piece.**

**Peek never carried.** (Added to the batch.) A record screen that declares `<parameter name="peek"/>` had `peek=true`
in every URL built while rendering it (declared parameters are added from the context), so a form's answer in the
peek pane moved the page to the compact record. `screen/url.rs` leaves `peek` out of a screen's `parameter_items`
(`NEVER_CARRIED`), which every built URL, the static link parameters, menu items and the redirect parameters read; the
screen still reads `peek` from the request. There was no `peekId` exclusion server side: the client keeps that one.

**Files.** F1: `ScreenSupport.js`, `ScreenQvt.js`, `ScreenQvtStatic.js`, `WebrootVue.qvt.js` (`m-display`, `m-field`,
`moqui.densityState`) and its `WebrootVue.qvt.render.js`, `WebrootVue.qvt.css`; `crates/moqui-tui/src/layout.rs`. F5:
`WebrootVue.qvt.js` (`moqui.recordWalk`, the shell), `QvtConfig.js`, `ScreenQvt.js`; `crates/moqui-tui/src/session/walk.rs`,
`session/mod.rs`, `keys.rs`, `ui/draw.rs`. Peek: `crates/moqui-core/src/screen/url.rs`. Docs: `docs/ui/Qvt-Client.md`
(Preferences, Keys, Peek), `docs/ui/TUI.md` (Keys, Widths).

**Tests.** `moqui-core` `screen::tests::qvt::a_field_that_only_shows_a_value_is_marked_for_the_compact_text_form`
(fixture `fields-text.xml`, qvt and html) and `a_url_built_in_a_peek_render_does_not_carry_peek` (fixture `Peek.xml`,
`Peek/Order.xml`); the qvt and static goldens rewritten for `m-field-ro`, `m-id`, `read-only` and the `data-*` page
attributes. `moqui-tui` `tests/layout.rs` `gallery_list_outline` (beside at 72, above at 39), the 72x24 snapshots,
`session::walk::tests`, `tests/keys.rs` `the_record_before_and_after_open_on_brackets_over_the_list_it_was_opened_from`
(both schemes). Webroot client: "compact density draws a field that only shows a value as label and value text, in
columns" (`WebrootVue.qvt.fields.spec.js`, real Vue, Quasar and the style sheet at 1440 px; a field-row-big display
keeps its box) and "a record opened from a list row walks that list's page" (`WebrootVue.qvt.shell.page.js`: the
shell's own bindings, `stepRecord`, the click handler and the watcher from `qvt.rootOptions`). `session::walk::tests`
also covers rows that open different screens and stale walks; the keys test drops the walk when the list is found
again. BOSS patterns checked against the gating: `Shared/PromotionDetail.xml` (displays in a `field-row-big` for a user
who may not edit: they keep their boxes) and `Shared/WorkItemDetail.xml` `parentName` (an anchor link or a display in
conditional fields, in a `field-row`: text form in its cell); the fixture `fields-text.xml` holds both shapes. Checked once by hand in the real shell (System ›
User Accounts: `1 of 195`, `]` to `2 of 195`, `[` back), not kept as a spec.

**Left.**

- The terminal's walk starts from a row open only: it has no peek pane, and its palette's provider rows start none (the
  browser's do).
- (Round 2 closed: across pages, peek's Open full and the palette in the browser, the agent's `[`/`]`. Round 3: Marble's
  order header shows its fields as display text, r2adopt.)

## F3 and F7

**F3: row keys on a browser list.** Built Dec 9, 2026 (batch `fw3`).

- **The pattern: roving tabindex.** A form-list's rows (`.tbody .tr`, not the first, second, last, sub or total rows, nor
  a tree's) are focusable: the first `tabindex="0"`, the others `-1` (`ScreenQvt.js`, `ScreenQvtStatic.js`'s row slot,
  `m-static-form-list`'s columns rows, `m-form-list`). Tab reaches a list once, on its current row; a click focuses a row
  and the shell's `focusin` makes it the one Tab comes back to (`listKeys.rove`). Chosen over `aria-activedescendant`
  because the focus is then on the row itself: the browser scrolls it into view, `:focus-visible` draws the ring, a
  screen reader reads the row, Tab goes on into its links and fields; the div tables have no grid roles for an active
  descendant, and Quasar's controls take the focus themselves. The tree view keeps its own treegrid keys (the same
  pattern). CSS: the focused row has the hover tint, and with the keys a line above and below its cells.
- **The keys** (`moqui.listKeys`, `WebrootVue.qvt.js`), on a focused row only, never in a field or a control of it:
  Up/Down and `k`/`j` move, Home/End; Enter opens the row as the terminal picks it: the link in the cell of the list's
  `row-open-field` (the macros mark that cell `data-row-open`), else the first link to another screen, else the first
  link; with no link it edits. `e` edits: the row's first field (a list with a `transition` edits in place), else the
  button of its first dialog (`m-container-dialog` and `m-dynamic-dialog` now put `data-dialog-id` on what opens them).
  Space clicks the row's selection check box. `f` focuses the first find field of the list's head, else presses its Find
  Options dialog (`<list>_hdialog`).
- **Precedence.** Tried last in `moqui.keymap.handle`: after every registered binding (shell, app keymaps, components,
  F5's `[`/`]`) and after the screen's own keys (F2), so a list key shadows none of them. No change to
  `moqui_lib::shortcut::RESERVED`: `j k e f` and Space are in it already (the terminal's), and the others are not
  printable. The `?` overlay lists the keys under "A list row" while the page shows such a list (`keysList` and the
  `list*` labels in `QvtConfig.js` and `qvt.shellLabels`).
- **Peek, unified.** A move fires the bubbling `m-row-current`; `m-list-views` with the pane open shows that row
  (`onRowCurrent`). Its own Up/Down leave a focused row to the row keys, and from elsewhere in the list view they peek the
  next row and focus it, so the keys after are the row's.
- **Plain html and the terminal** unchanged (the terminal had them).

**F7: a dialog that stays open after a successful save.**

- **Where.** `keep-open="true"` on `container-dialog` and `dynamic-dialog` (the dialog is what stays), with
  `keep-values="partyId, fromDate"` naming the fields that keep the user's value for the next entry; documented in
  `mr-xml-screen.xsd`. Not on the form: a dialog is the unit that closes, and a dynamic dialog's form is another screen's.
- **Browser.** The dialogs provide themselves as `mKeepOpen`; `m-form.handleResponse`, on an answer with no errors in such
  a dialog, does not follow `screenUrl`/`redirectUrl`, ignores a `submit-hide-id` naming the dialog, and calls
  `moqui.keepOpen.submitted`: the form's fields back to their first values but the kept ones, its errors cleared, the
  dialog's first field focused (`m-dialog.focusFirst`, `focus-field` first), the message shown as usual, and the screen
  behind loaded again (`reloadSubscreens`; only the form's `submit-reload-id` container when it names one). The page
  loading again makes the dialog anew, so it leaves `{values, url}` under its id in `moqui.keepOpen.entries`; the dialog
  made with that id on the same screen within 30 s takes it once (`reopen`), opens, and its forms take the values in
  `created` (fresh first values from the server, kept ones over them); a dynamic dialog loads its screen again. Closing
  the dialog drops the entry.
- **Terminal.** `ScreenTui.js` sends `keepOpen` and `keepValues` on `dialog` and `dynamicDialog` (row dialogs too);
  `forms::Index.keep_open`; `transition_reply` keeps the dialog overlay, drops the edits but the kept fields', reloads the
  screen shown (never the answer's screen; the `background-reload-id` container alone when named), asks a dynamic
  dialog's body again, and focuses the dialog's first field.
- **The entry row (MR-Upgrade §5.4, §5.6) is not this mechanism.** What exists: a `form-single` with `focus-field`
  (`focus-field="productId"`) beside or under the lines posts, the transition answers with the screen (`url="."`), and
  the screen comes back with the cursor in that field, in both clients (`m-form` focuses `focus-field` on mount; the
  terminal's `setFocusField`). Marble can build the order entry row that way now, or with an "Add line" `container-dialog
  keep-open="true" keep-values="..."` for a run of lines. A `form-list`'s own `focus-field` (the XSD says "in the first
  row") is honored by no client, and its `last-row-field` add row (with `transition-last-row`) gets no focus after a save:
  left.

**Follow-ups from the F1/F5 review** (same batch).

- `st.textBox` is reset when an `m-field-ro` box closes (`$v.fieldBoxClose` in `ScreenQvt.js`, the box's close in
  `ScreenQvtStatic.js`), so a later box-less widget cannot inherit the text form.
- The walk's staleness ignores the list's client-state parameters, `peekId` and `treeLevel` (`recordWalk.CLIENT_STATE`,
  `walk::CLIENT_STATE`): a peek or a tree level written into the list's URL no longer drops it.
- A 401 (an expired session, or one the server ended) drops the browser's walk: `moqui.handleAjaxError` and the shell's
  `reLoginCheckShow`. The terminal already dropped it when it asks for a login (`ask_login`).

**Files.** `ScreenQvt.js`, `ScreenQvtStatic.js`, `ScreenTui.js`; `WebrootVue.qvt.js` (`moqui.listKeys`, `moqui.keepOpen`,
`m-container-dialog`, `m-dynamic-dialog`, `m-form`, `m-form-list`, `m-static-form-list`, `m-list-views`, the keymap, the
shell) and `WebrootVue.qvt.render.js`; `WebrootVue.qvt.css`; `QvtConfig.js`; the two XSDs; `crates/moqui-tui/src/{model,
forms}.rs`, `session/{submit,walk}.rs`. Docs: `docs/ui/Qvt-Client.md` (components, Dialogs that stay open, Keys, Peek,
Next and previous record), `docs/ui/TUI.md`.

**Tests.** `moqui-core` `screen::tests::qvt::a_list_row_takes_the_row_keys_and_a_keep_open_dialog_says_so` and
`screen::tests::tui::a_keep_open_dialog_reaches_the_terminal_with_the_fields_it_keeps` (fixture `render/entry.xml`); the
qvt, static and script goldens rewritten (`tabindex` on rows, `$v.fieldBoxClose`); `moqui-tui` `tests/dynamic.rs`
`a_keep_open_dialog_stays_after_a_save_with_its_form_started_again` and `session::walk::tests` (client state). Webroot
client: "a list's row keys move, open, edit, select and find on a focused row, after every other key and never in a
field" (`WebrootVue.qvt.views.page.js`), "a keep-open dialog stays after a save, its form started again but for the kept
fields, and the screen behind loads again" and the walk test's peek, tree-level and 401 checks
(`WebrootVue.qvt.shell.page.js`).

**After review** (same batch).

- F7: the page reload after a save sets `reloadTarget` (a cached server-static screen was kept, so neither the list nor the
  dialog came again); an entry is left only when the page reloads (not for a `submit-reload-id` container), and what the
  user types before the dialog is made anew goes with it (`keepOpen.leaving` in the dialogs' `beforeUnmount`, `keptTyped`);
  a link's hidden form and a list's row forms in the dialog take no part. The terminal focuses the form's `focus-field`,
  else its first field (`focus_first_field_in_scope`), also for a dynamic dialog's body.
- F3: `listKeys.settle` in `m-form-list` and `m-static-form-list` (`mounted`, `updated`) keeps exactly one row at
  tabindex 0 after a sort, a page or a fetch; Enter on a `row-open-field` whose link posts presses its button; a link to
  this screen's path or under it (a transition) is not "another screen"; `e` prefers the edit dialog, then the edit link
  (`listKeys.isEditName`: the word edit or update in the dialog id or text); a focused row is described by a hidden hint of
  the keys (`aria-describedby`), with no `aria-selected` (no grid roles); the focus ring has a transparent outline for forced
  colors.
- Tests for the follow-ups: `fields-text.xml` has a box-less display after a shows-only box (not drawn as text);
  the shell page test runs `moqui.handleAjaxError`'s 401 and sees the walk dropped.

**Left.**

- (Round 2 closed: grid roles and `aria-selected`, "nothing to open", the list's `focus-field` and add row, no flicker.
  Round 3: `m-form-list`'s grid roles.)

## Fixes from the record passes

What the Marble record passes ran into (batch `fw4`, Dec 9, 2026), each reproduced on a framework fixture first.

- **A dialog's key, and Caps Lock.** In a real page (`WebrootVue.qvt.entry.spec.js`, and once in the real shell on a probe
  gallery screen) a `dynamic-dialog`'s key and a `container-dialog`'s key in a section of a tab panel open their dialogs: the
  macros and the components were right. What failed was the match: `keymap.matches` asked `shiftKey` for a capital, so a key
  event of `B` with no Shift (an automation's) never pressed `B`. The rule now (after review): a letter typed alone with Caps
  Lock off is the character typed (`KeyboardEvent.key`); with Caps Lock on (`getModifierState`) the letter and the Shift key
  decide, as before, so Caps Lock changes no key (`g` chords and the row keys act, Caps Lock with b is `b`); with Ctrl, Alt
  or Cmd the Shift key counts. The terminal reads the character its terminal sends (Caps Lock with b is `B` there); one that
  reports keys as `CSI u` has its Shift and Caps Lock bits read that way (`decode::take_kitty`). The `x` that "did not open Close" did not reproduce: a page whose form has a `focus-field` starts
  with the focus in that field, where a screen key is typed into the field (documented under Keys).
- **`_openDialog`.** The browser opened a dialog named by `_openDialog` only from the server-merged macros (`open-dialog`);
  a server-static screen's template holds no request data, so Edit Supplier's `?_openDialog=BuyingProfileDialog` opened
  nothing. `m-container-dialog` and `m-dynamic-dialog` now open when the screen's query (`mScreen`, else the page's
  `currentParameters`) names their id (`moqui.openDialogAsked`); it opens once for the page's URL (`moqui.openedDialogs`,
  until the next `setUrl`; fw7 replaced fw4's taking the parameter out of the URL, which made the screen load again and
  closed the dialog it had opened: BOSS's MarketingSendWalk). The terminal opens the named
  dialog when a screen is gone to with it (a transition's answer, a link), not on its reloads (`level_reply`), and then
  leaves the cursor in the dialog rather than an entry row's field.
- **Keep-open reset.** The form started again after a keep-open save showed Required on its emptied fields: the rules ran
  on the change. `keepOpen.submitted` calls the form's `resetValidation` once the fields are drawn.
- **focus-field after a submit.** The browser focused a form's `focus-field` on every mount (so a reload by another form,
  or a keep-open dialog's save, took the cursor from where the user was) and, for a drop-down, focused its hidden select
  (nothing). `moqui.formFocus`: a screen gone to focuses as before; after a reload of the same screen only the form whose
  submit was answered with it focuses its field; the element is the shown control of that name (a drop-down's search
  input). The terminal kept the focus on the submit button: the form node now carries `focusField`, and a submit answered
  with the screen shown puts the cursor back in it when the screen comes (`focus_after`); another form's save leaves it.
  A form-list's `focus-field` ("in the first row") is still honored by no client: left (a list has no single row form to
  come back to; Marble's entry rows are form-singles).
- **Status-bar keys.** `status-bar shortcuts="OrderApproved:a, OrderCompleted:F"` (XSD documented): the key of the button of
  each status the bar may move to, fixed text. Browser: `m-status-bar`'s `shortcuts` prop puts `data-shortcut`,
  `aria-keyshortcuts` and the `m-kbd` hint on the button (`moqui.statusShortcuts`), pressed as its click with its
  confirmation; plain html writes `accesskey`; the terminal gives the key to the transition's link (`ScreenSupport
  statusShortcutsOf`). `moqui lint --screens` checks each pair as a shortcut in the screen's scope
  (`moqui_lib::shortcut::pairs`), and reports a pair with no status.
- **A box remembers.** `m-container-box` with an id opens as the user left it, by the screen's path and the box id in
  `localStorage` (`moqui.boxMemory`, try/catch, the latest 500); the terminal keeps it for the session (`box_memory`).
- **html accesskey** on a `container-dialog`'s and a `dynamic-dialog`'s button.
- **`--db snapshot` restore: "component mr-mantle is not loaded".** A real framework bug, shown by the worktree layout. A
  runtime with no `components/components.xml` on disk (the worktree setup copies none) reads the binary's built-in one
  through the vfs, which the host mounts on the runtime. The scratch runtime linked the manifest only when it was on disk,
  and nothing mounts the built-in files on the scratch except a data load (`ensure_runtime`): a run that loaded booted fine,
  a run that restored the day's snapshot booted with the framework alone. Reproduced with a copy of the layout (second run
  failed every time). `scratch_runtime` now writes the manifest the runtime reads when it is not a file of its own.
  (`runtime/save` was not shared between runtimes.)
- **A list link's text that is a localized template** (Marble's Find Asset Product column, `text="ProductNameTemplate"`)
  showed the first row's text on every row in qvt and html: the macros cache the texts with no `${` per render, and this one
  has its `${}` in the LocalizedMessage. `xc` now expands per row a text whose localization holds `${`. Followed and
  disabled links alike (the stock batch saw it on disabled ones). A server-static template showed the pattern itself
  (`ec.l10n.localize`): such a text is now `ec.resource.expand` with the localized pattern's expressions in its table
  (`ScreenQvtStatic.js` `exp`; the pattern of the locale the template is built in, and the catalog's in the browser).
- **The terminal pass** (added to the batch): a blank `display text=" "` between a cell's links added a line to every row
  (`$addPart` trims); a `field-row-big`'s title is drawn as its row's label (a text node first in the row); `moqui lint
  --screens` puts the browser-only parts of `template/` screen files (section-include targets) on the TUI worklist.

**Files.** `WebrootVue.qvt.js` (`keymap.matches`, `moqui.formFocus`, `moqui.openDialogAsked`, `moqui.boxMemory`,
`moqui.statusShortcuts`, `keepOpen.submitted`, `m-form`, the dialogs, `m-container-box`, `m-status-bar`, `setUrl`) and its
`WebrootVue.qvt.render.js`; `ScreenQvt.js`, `ScreenQvtStatic.js`, `ScreenHtml.js`, `ScreenTui.js`, `ScreenSupport.js`;
`mr-xml-screen.xsd`; `crates/moqui-tui/src/{decode,forms,model}.rs`, `session/{mod,submit,structure}.rs`;
`crates/moqui-lib/src/shortcut.rs`; `crates/moqui-devkit/src/{shortcut_lint,screen_lint}.rs`;
`crates/moqui-host/src/test_cmd/fixture.rs`. Docs: `docs/ui/Qvt-Client.md`, `docs/ui/TUI.md`, `docs/dev/Practices-App-Dev.md`.

**Tests.** Webroot client `WebrootVue.qvt.entry.spec.js` (new, real Vue and Quasar: the dialogs' and a status bar's keys,
`B` with Shift and alone, Shift with Caps Lock as `b`, `_openDialog`, the box memory; focus-field on a drop-down, after the
submitted form's reload only, and a keep-open form with no Required: the last fails on the old code), the F2 test's key
matching (`WebrootVue.qvt.shell.page.js`). `moqui-tui` `tests/dynamic.rs`
`a_submit_answered_with_this_screen_puts_the_cursor_back_in_its_focus_field`,
`a_dialog_named_by_open_dialog_opens_when_its_screen_is_gone_to`, `tests/structure.rs` (box remembered), `decode`
(CSI u letters). `moqui-core` `screen::tests::qvt::a_status_bar_shows_the_stages_and_the_transitions_of_the_flow` and
`tui::a_status_bar_has_its_stages_and_a_link_per_transition` (fixture `status.xml` with `shortcuts`), the html accesskeys
in `a_shortcut_marks_its_element_and_shows_its_key`, `widgets::a_localized_template_link_text_is_each_rows_own` (fixture
`Render/RowTemplates.xml`; fails on the old code), `tui::a_blank_cell_text_adds_no_line_and_a_big_rows_title_is_its_label`
(fixture `tui-rows.xml`); goldens `status.qvt`, `Static/golden/render/status.html`, `tui-dialog.js`, `tui-dynamics.js`.
`moqui-lib` `shortcut::tests` (pairs), `moqui-devkit` `shortcut_lint::tests` (a status bar's keys), `screen_lint` (a
template's worklist part), `moqui-host` `test_cmd::fixture::tests::the_scratch_runtime_gets_the_manifest_the_runtime_reads_from_the_binary`.

**Left.**

- In the terminal, with Caps Lock on, a letter whose capital something binds acts as the capital, and the screen's
  small-letter keys do not act (a terminal sends Caps Lock with b as it sends Shift+b, `B`, and says nothing of which); a
  capital nothing takes acts as its letter for the scheme's keys and the layers (Round 2).
- (Round 2 closed: the list's `focus-field` and add row, screen keys in an untouched focus field, the box memory by the
  holding screen.)

## Round 2

Batch `r2fw`, Dec 9, 2026: the Left lists above, in the order MR-Upgrade §11 gave them.

- **A form-list's `focus-field` and its add row.** The field goes to the first row that takes input in it (an input
  widget, not a display): a first or second row with its own transition, else the first data row, else a last row with
  its transition (`ScreenSupport takesInput`). Browser: the row's `m-form` takes `focus-field` (a multi form `name_0`);
  a special row with a transition takes `refocus-field` (the list's field, else `*`, its first field) and focuses it only
  after its own save answered with the screen (`formFocus.again`), never as the page is drawn; `m-static-form-list` takes
  `focus-field` and `focus-rows`. Terminal: a first, second or last row with a transition, drawn by no client before, is
  now a form after the list (`ScreenTui.js specialRowCode`: its fields in a `row` under the column titles, its hidden
  values, the transition, `focusField` for the cursor after its save); the screen's focus is the add row's field, or the
  list for a data row (rows are edited in their own scope). XSD `form-list@focus-field` documented.
- **Screen keys in an untouched focus field.** A text field a `focus-field` put the cursor in as the page was drawn (not
  after its own submit, not in a dialog) is `formFocus.placed` while empty and untouched (no input, mousedown or blur);
  `keymap.handle` then tries the screen's keys there. Only the screen's keys: a `g` chord or `c` still types.
- **The terminal's shell indicator and quick create.** The session asks `/shellIndicators` when the shell data comes and
  again on a push whose topic a `refreshOn` prefix starts (`link::indicators_of`, `Purpose::Indicators`); the title line
  draws each as `[label]` before the counters, a click opens its url (`Target::Tab`), the palette lists it by its title.
  `ScreenTui.js` sends the `context` element as a `context` node (`Node::Context`: entity, record, title; not drawn), and
  quick create (the `+` menu and the palette) adds `recordEntity`, `recordId` and `recordTitle` of the last one shown, as
  the browser's `+` does; `requiresRecord` kinds are kept by the host (`ShellAction.requires_record`) and offered only on
  a screen with a record.
- **CSS** `m-record-band` and `m-action-row` (`WebrootVue.qvt.css`, after the record walk's): the band a heading's weight
  at 1.125 rem, inset 8 px; the row a wrapping flex line, gaps 4 by 6 px, rows close; tighter under compact density.
  Marble uses them on Asset Detail, Edit Product, Price Change, Edit Facility, Edit BOM, Edit Run, Receive Purchase,
  Adjust Stock and the production order template.
- **Box memory by the holding screen.** The macros write a key of the screen rendering the box (an FNV hash of
  `sri.getActiveScreenDef().location`: no location reaches the page): `m-container-box memory-key` (qvt and static), the
  terminal box node's `memory`; both clients key the memory by it, else by the path as before. A record header's box is
  remembered across the record's subscreens. Old memories (keyed by the leaf's path) are not read.
- **F5 across pages.** Browser: a walk of a whole page keeps `page` and `size`; past its edge the shell asks the list's
  url at the next `pageIndex` with `renderMode=tui` (the JSON model the terminal reads, so no screen is drawn) and
  `recordWalk.fromModel` keeps each row's first link to the same screen; a page answered as another index is refused.
  Peek's Open full starts a walk of the page's rows by their peek key; a row of a palette provider group (a find the
  server answered, Marble's record codes) starts one over the group's rows to the same screen (`palette.walkOf`).
  Terminal: `RecordWalk.page`/`size`, `other_page`, `of_other_page`; `Purpose::WalkPage` loads the list screen's page as a
  model (`walk_page_reply`), on the same subscreen. The terminal has no peek and its palette rows start no walk.
- **Browser accessibility.** The div tables are grids: `role="grid"`, `rowgroup`, `row`, `columnheader`, `gridcell` in
  `ScreenQvt.js`, `ScreenQvtStatic.js` and `m-static-form-list`; the row at tabindex 0 is `aria-selected="true"`, the
  others `false`, kept by `listKeys.mark` (rove, settle). Enter with nothing to open or edit says "Nothing to open on this
  row" (`labels.listNothingToOpen`). A keep-open dialog made again by the page's reload opens with no transition
  (`reopened`, `m-dialog instant`: `transition-duration` 0) until it closes.
- **The agent mode** (`ui/agent.rs`): `help` lists the screen's own keys and, on a record of a walk, `[ ]` with its place;
  `elements` marks an element's key (`[key h]`, `"key"`); `key [` / `key ]` step, other pages included.
- **Caps Lock in the terminal.** Feasible in part: a terminal sends Caps Lock with b as `B`, as it sends Shift+b, and says
  nothing of which (a plain byte; `CSI u` only when the terminal reports keys so, which the client does not ask for). So a
  capital letter typed alone that nothing takes (no layer, no scheme key, no screen key; after `g`, no chord) is tried as
  its small letter for the layers and the scheme's keys (`KeyPress::capital_alone`, `Session::dispatch_key`), never for a
  screen action's key (after review: Shift+d must not press a `d` Delete); a capital something takes keeps it. Left: under
  Caps Lock the screen's small-letter keys do not act, and a letter whose capital is bound acts as the capital.
- **Lint across files.** `moqui lint --screens` reports a screen key that a screen above it on the same page has: its
  parent by directory (`Order.xml` over `Order/Items.xml`) or by a `subscreens-item` location, up the chain
  (`shortcut_lint::across`, run after every file is read). "Unique across an app" is read as unique among the screens
  drawn together; the same letter for the same action on two records is Marble's convention and is not a finding.

**Files.** `ScreenQvt.js`, `ScreenQvtStatic.js`, `ScreenTui.js`, `ScreenSupport.js`; `WebrootVue.qvt.js` (`formFocus`,
`m-form`, `m-static-form-list`, `m-container-box`, `m-dialog`, the dialogs, `keepOpen`, `keymap.handle`, `recordWalk`,
`listKeys`, `palette.walkOf`, `m-list-views.openFull`, the palette, `stepRecord`) and `WebrootVue.qvt.render.js`;
`WebrootVue.qvt.css`; `QvtConfig.js`; the two XSDs; `crates/moqui-tui/src/{model,forms,keys,link,layout,state,lib}.rs`,
`session/{mod,shell,shortcuts,structure,walk}.rs`, `ui/{agent,draw}.rs`; `crates/moqui-host/src/tui.rs`;
`crates/moqui-devkit/src/{shortcut_lint,screen_lint}.rs`. Docs: `docs/ui/Qvt-Client.md`, `docs/ui/TUI.md`.

**Tests.** `moqui-core` `screen::tests::qvt::a_list_focus_field_goes_to_the_first_row_that_takes_it_and_an_add_row_comes_back_to_it`
(fixture `render/entry-list.xml`, with the box's `memory-key`), `tui::a_list_add_row_is_a_form_after_the_list_and_takes_the_focus_field`
(and the box's `memory`), `tui::a_screen_context_reaches_the_terminal_as_its_record`; the qvt, static and script goldens
rewritten for the grid roles, and `WebrootVue.qvt.render.js` for the dialogs. `moqui-tui` `tests/shell.rs`
`the_shell_indicators_are_chips_and_quick_create_takes_the_screens_record`, `tests/structure.rs`
`a_box_is_remembered_by_the_screen_that_holds_it_across_its_subscreens`, `tests/keys.rs`
`a_capital_nothing_takes_acts_as_its_letter_and_a_bound_capital_keeps_its_own` and the walk test across pages,
`tests/agent.rs` `help_and_elements_give_the_screens_keys_and_brackets_walk_the_list`, `session::walk::tests`
`a_whole_page_walk_goes_on_to_the_page_before_or_after`. `moqui-devkit` `shortcut_lint::tests`
`a_key_a_screen_above_on_the_page_has_is_reported_across_files`. Webroot client `WebrootVue.qvt.entry.spec.js` "an add row
comes back to its field after its save, and the screen's keys act in an untouched empty focus field"; the walk test of
`WebrootVue.qvt.shell.page.js` (the next page read as a model, a page answered as another refused, the palette's walk).
`moqui-host` `tui::tests::quick_create_keeps_record_required_kinds_marked` (was: left out).

**Run.** `cargo lint` and `cargo lint-min` clean; `cargo test -p moqui-core --lib` 2625 passed; `cargo test -p moqui-tui`
all passed; `cargo test -p moqui-devkit --lib shortcut_lint` 3 passed; `cargo test -p moqui-host --lib tui` 18 passed;
`moqui test-client webroot --offline` (debug build) 696 features passed. No framework `test/*.spec.js` was touched.
`moqui lint --screens` on the runtime: no screen key findings (none across files in Marble today). Prettier was not run on
the JS: `WebrootVue.qvt.js`, `ScreenTui.js` and the entry spec were not Prettier-clean before this batch.

**After review** (same batch). A focus-field's field takes the screen's keys only in a form-single (not a list's row or
add row, where "apple" would fire `a`); the static list writes its in-place query on its table (`data-list-query`), which a
walk's list takes (`recordWalk.listOf`), so the next page keeps an in-place sort; peek's Open full walks only when every row
has a key; the terminal's page reply is applied only to the walk it was asked for (`WalkTurn.list`, cleared when a walk is
kept or dropped) and its failure names the page before for `[`; the Caps Lock fallback never presses a screen action's key;
the lint walks the screens above breadth first, and counts a parent only when it draws its subscreens and none above a
`standalone` screen. Tests added: the add row typing in `WebrootVue.qvt.entry.spec.js` and a box's `memory-key` there; the
grid's `aria-selected` and "Nothing to open" (`WebrootVue.qvt.views.page.js`); peek's Open full and a reopened dialog
(`WebrootVue.qvt.shell.page.js`); `session::walk::tests::a_page_reply_for_another_walk_is_left_and_a_failure_names_its_page`;
the lint test's standalone and dialog screens; the Caps Lock test now has `H` press no `h` screen key.

**Home pins and recent records** (built after review, same batch). `saved-find-pins` and `recent-records` (mr-xml-screen.xsd)
are written by the screen's load as a section of links (`screen/home_widgets.rs`, also read so by `moqui lint --screens`), so
every mode draws them. Pins: `HomeServices.get#SavedFindPins` lists the user's saved finds whose form's screen is under
`screen-root` (paths from `ec.screen.getScreenInfoList`, kept 10 minutes) and counts each through the list's `actions/<form>`
request rendered as the user from `screen-root`, in a transaction of its own rolled back (a refusal marks no caller's
transaction), kept 60 s per user, active organization and find (Marble's `ListFind.queueLinks` keeps its counts the same way
but counts each queue with its own entity find, so only its rule was lifted, not its code); no `pageSize` is sent, since a
request's page size becomes the user's preference. Recent: `moqui.screen.UserRecentRecord` (transactional, never cached, pk
user, entity, id; an index on user and date), written by `note#RecentRecord` from `/apps/recentRecord`, which the browser's
shell (`noteRecentRecord`, on `screenRecord`) and the terminal (`note_recent_record`, after a leaf or parent comes) post once
for each record and screen; written again only after a minute, the latest 50 kept. `get#RecentRecords` reads each record by
its one primary key field as the user when it lists them, so one the user can no longer see is not shown (stored records are
never trusted for visibility). The services are `ALL_USERS` without inherited authorization (`HomeWidgetServices`). Tests:
`moqui-core` `screen::home_widgets::tests` (2), `moqui-tui` `tests/shell.rs` `a_record_shown_is_posted_once_as_a_recent_record`,
framework spec `HomeWidgets` (5 features, fixtures `test/screen/Home*.xml`: counts as the user, kept a minute, an always-actions
refusal, kept once a minute, the latest 50, a deleted record and another user's not listed, the terminal's render).

After the second review (same batch): a recent record's visibility was an entity read under a non-inheriting service, which
a user whose entity access comes from screen grants (Marble's) never passed, and ADMIN passed unfiltered; it is now the
record's screen rendered as the user (`<path>` then each level above as `<level>.tui`, in a rolled-back transaction) holding
that record's `context`, so `recent-records` takes `screen-root`; no entity the client named is read, and a refusal's failure
row is rolled back. The pins count the first 12 within 3 s; the form name in a stored location must be a plain name; the
caches `moqui.home.pin.counts`, `moqui.home.pin.paths` and `moqui.home.recent.visible` are bounded with an idle expiry
(MoquiDefaultConf.xml). Recent records keep no credential-like parameter (the terminal model's list and names like token,
password, resetCode). The recent rows are written with authorization off (the service is every user's, the rows the user's
own). `UserRecentRecord` has its own section, `viewCount` documented. The spec runs the recent records as a user with only a
screen grant and an entity filter (on `spec.home.FilteredRecord`, a test entity outside `moqui.*`, which filters never
narrow): another organization's record, a deleted one, one behind a denied screen and another user's are not listed, and the
failure rows stay as they were. Fixtures now require authentication, so their screens' authorization applies. After the third review: each check render is fenced and
may only show a screen (`ec.screen.render`'s new `fenced` and `screensOnly`, the agent render's fence and hold gate, and a
404 for a transition target; `ec.screen.pathTarget` reads where a path goes), so a stored `Order/updateStatus` never runs:
the check refuses such a path before it renders, and `note#RecentRecord` refuses one the webroot resolves to a transition.
The levels checked stop at 6 and at the listing's deadline (a check cut short is not cached).

**Left.**

- In the terminal, under Caps Lock the screen's small-letter keys do not act and a letter whose capital is bound acts as
  the capital (above). Its palette rows start no walk, and it has no peek.
- (Round 3 closed: the palette's Recent from `get#ShellRecentRecords`, `m-form-list`'s grid roles; Marble's adoption was
  Marble's r2adopt.)

## Round 2 terminal fixes

Batch `r2tui`, Dec 9, 2026: what two terminal validation passes of Marble found in the terminal client and its agent mode.

- **Capital screen keys** (`keys.rs parse_chord`). A chord's letter kept the case of nothing (names were lowered whole),
  so `key L` pressed `l`. A letter alone keeps its case, `Shift+L` is the capital (as a terminal sends it), and with Ctrl
  or Alt case does not matter (`Ctrl+K`).
- **Radios** (`ui/agent.rs choose_radio`). `set <radio> <value or label>` chooses the option as Right does; one it does
  not have is refused with its options. `do` on a radio still points to `set`.
- **Drop-downs with no value** (`forms::takes_first`). As the browser's `m-drop-down` (and qvt's render): a drop-down that
  may not be empty, is not multiple and whose first choice has a value takes it; a `required-manual-select` (now sent,
  `requiredManualSelect`) only with one choice and no submit on select. From its own options it is the value the screen
  starts with (an original, not an edit, `Edits::set_start`); from loaded options (`apply_choices`) it is an edit when
  the value was emptied by an edit. A dynamic drop-down that depends on another field loads its options as the screen comes
  (`load_start_choices`, the browser's `options-load-init`), so its one choice is taken. A dependent list whose new options
  lack the value now takes the first rather than staying empty (the old `keys.rs` test asserted the empty value).
- **The row editor's labels** (`ScreenTui.js fieldTitleExpr`, `rowFieldOpts listTitle`). A list row's field with no title
  of its own (a `conditional-field`) is titled as its column: the header-field's, else the default-field's title, not the
  name ("Type", not "Item Type Enum ID"). The add row's fields use the same rule.
- **`set` on a drop-down that opened no list, or a multiple one** (`choose`, `choose_many`). Whatever F4 opened instead is
  closed again; a multiple drop-down takes values or labels separated by commas (Enter in its list toggles nothing, so the
  one-choice path chose nothing or the wrong one, MIGRATION-REVIEW-NOTES' "Fiscal Bi-Week"). The plain one-choice `set`
  in the row editor closed its list in every case tried.
- **`field-row-big`** (`ScreenTui.js $titledRow`; `layout.rs flow_row`, `FormLine::Parts`). The title is written only when
  a field of the row is not hidden (the row's nodes are captured first); an address's rows in a phone-only form draw
  nothing. A field row of short parts (a title, label widgets, untitled inputs) lays out on one line where it fits, the
  title in the form's label column, each titled field with a label as wide as its title, wrapping under the first part
  with a label widget kept beside its input; rows of titled inputs keep the cells rule.
- **Narrow boxes** (`LaidBox.toolbar` is lines). A box's toolbar wraps inside the box (`wrap_inline` at its inner width),
  and is drawn after the box's right edge is set, so it is clipped there; it ran past the border before.
- **Scrolling back up** (`draw.rs`). Going up to the first item of the focus order (a list at its first row) scrolls the
  lines above it into view as far as it stays shown.
- **Server-search labels** (`load_start_choices`). The render's label lookup (`getFieldTransitionValue`) needs the fields
  a drop-down depends on, which only the form has, so a dependent search drop-down showed its id; as the browser's
  `options-load-init`, it asks for its value as the term as the screen comes and takes the label from the answer.
- **Screen keys in a placed focus field** (added by the coordinator). As the browser's `formFocus.placed`: the text field a
  form-single's `focus-field` put the cursor in as a screen was gone to (not after its submit, not in a dialog, not a list's
  `<list>_last` add row) takes the screen's own keys while empty, until any key (`Session.placed`, `placed_shortcut`).

**Tests.** `moqui-tui`: `tests/agent.rs` `key_presses_a_capital_screen_key`, `set_chooses_a_radios_option_by_value_or_label`,
`set_on_the_row_editors_drop_down_closes_its_list`; `tests/dynamic.rs`
`a_drop_down_with_no_value_takes_its_first_choice_as_the_browser_does`, `a_search_drop_down_shows_its_values_label_before_a_search`;
`tests/keys.rs` `a_screen_key_acts_in_the_untouched_field_a_focus_field_placed` and the country test renamed
`..._a_missing_value_becomes_the_first_choice`; `tests/layout.rs` `a_box_toolbar_wraps_inside_a_narrow_box`,
`a_field_row_of_labels_and_untitled_inputs_is_one_line`; `tests/mouse.rs` `back_up_to_the_first_focus_shows_the_lines_above_it`.
`moqui-core`: `screen::tests::tui::a_rows_field_is_titled_as_its_column_and_a_manual_select_is_marked`, and
`a_blank_cell_text_adds_no_line_and_a_big_rows_title_is_its_label` with a row of ignored and hidden fields (fixture
`tui-rows.xml`).

**Run.** `cargo lint` and `cargo lint-min` clean; `cargo test -p moqui-tui` 391 passed; `cargo test -p moqui-core --lib
screen::tests` 473 passed after the tui script golden was rewritten (`UPDATE_GOLDEN=1`; the diff is the row field's title
expression); framework specs ScreenTui, HomeWidgets, EdgeScreens, AiOptOut, MapsPackages on the debug build, 29 features
passed. No macro shared with the browser changed, so `moqui test-client webroot` was not run. Checked in the agent on a
loaded runtime: the Phone dialog's row on one line with no Address titles, the invoice row editor's Product, Type and
Override GL Account labels, `key z` from Edit Product's New price opening its Audit log.

**After review** (same batch). A start load ran on every reindex (each reload asked again and dropped the chosen value,
so a save in between posted it empty): it is asked once per screen gone to (`Session.start_loads`), its choices put back
on each reload, and a value the client chose to start with is kept by a reload that keeps edits while the server sends
the value it replaced (`Edits.starts`); a start load that drops a value resets it as the starting value, never dirty.
The placed field's screen keys end on any mouse event, a paste, the agent's `type` and a focus move, as the browser's
mousedown, input and blur; an add row is told by its form node's `kind` `row` (`FormInfo.list_row`), not its name. The
column chooser offers a column titled `""` by its field's name. qvt's render (`ScreenQvt.js` drop-down) no longer gives a
`required-manual-select` of several options its first, as `m-drop-down`'s mount does not. TUI.md says a theme's
`STRT_TUI_KEYS` capital is the capital. Tests: `tests/dynamic.rs` `a_reload_keeps_a_start_loads_value_and_asks_once`,
`a_start_load_that_drops_a_value_leaves_the_screen_unchanged`; `tests/mouse.rs` `a_click_ends_the_screen_keys_of_a_placed_field`;
`tests/agent.rs` `type_in_a_placed_field_types_and_key_presses_the_screen_key`; `tests/keys.rs` `a_theme_keys_capital_is_the_capital`;
`moqui-core` `screen::tests::tui::a_qvt_manual_select_of_several_options_is_left_empty` and the chooser test's blank
title. Run: `cargo lint`, `cargo lint-min` clean; `moqui-tui` 396 passed; `moqui-core --lib screen::tests` 474 passed
(goldens, qvt included); `moqui test-client webroot --offline` 698 passed; the five framework specs, 29 features passed.

**Left.**

- An overlay menu over rows the agent's answer folds as empty losing its lower rows was not reproduced: the Actions menu,
  a box's button menu and the drawer over folded rows, at 132x43, drew whole. The menu and drop-down boxes are placed by
  the anchor's spot in screen rows and flip above it when they do not fit below; the agent folds only rows that are blank
  after the overlays are drawn. A repro (screen, size, keys) is needed.
- (Round 3: a row of links in a narrow box is its `box-toolbar`, as declared, and wraps and clips inside the box.)

## Always-actions errors

Batch `fw5`, Dec 9, 2026 (security). A record-scope guard in a screen's `always-actions` (`<return error="true">`, an
error message) refused the render, but not the implicit `actions` transition: `GET <screen>/actions/<formList>` answered
the rows of a screen whose path refused the request.

- **The render** (checked in every mode: html, qvt, tui, csv, text; xlsx makes no workbook) runs the screen's actions and,
  with any error in the message facade, writes the errors in place of the widgets (`render_section_of`). That is the rule
  the implicit endpoints now follow.
- **The `actions` transition** (`statics::run_actions_transition`) answers the errors (`{"errorCode","errors"}`, the
  status of `web::error_status`: 400 for a refusal) and none of the screen's data: after the path's always-actions, after
  its pre-actions, and after the screen's own actions for the package (`screen_package`) and a form-list's rows
  (`form_package`; a tree's nodes are behind the first two checks). A form-list with a find of its own now runs the
  screen's actions too before its rows, as the render does, so a guard there refuses its rows. `prepare_screen` walks no
  section after an error of the screen's actions.
- **`scanResolve`** answers the errors instead of resolving when the path's always-actions erred.
- **Not changed:** an explicit transition's `<actions>` still run after an always-actions error (Java's rule, so a
  transition can handle an error; its `service-call` does not run, and the error response answers). A read transition
  that sends JSON from its actions (a dynamic-options lookup) under a guarded screen should check
  `ec.message.hasError()` itself: tools' Agent Detail `getGroupList` now does (System › LLM's AgentAdmin guard). Marble's
  `downloadContent` transitions are being scoped in Marble separately. `screenDoc` (documentation text) is answered as
  before. `menuData` (`menu.rs`) logs an always-actions error and answers the menu's titles only: no change.

**After review** (same batch): one helper, `render::send_refusal_if_errors`, for every refusal; the check runs before the
static package's template is found and the saved find applied; a form's rows and a tree's nodes run the screen's actions
first (`prepare::run_screen_actions`) and refuse before the form is made; the qvt client shows a refused package's errors
in place (`qvt.packageFailure`) instead of a spinner. Docs: [Attack-Surface-Routes](../../docs/security/Attack-Surface-Routes.md#transitions-every-screen-has),
[Parity-Diffs](../Parity-Diffs.md) (Screen actions transition). Tests added: an ancestor's guard, a pre-actions error, a tree's
nodes; tools `AlwaysActionsRefusals` (AutoFind's restricted entity, getGroupList without AgentAdmin); the static page test of
a refused package.

**Screens that relied on the broken behaviour** (their guard refused the render while their actions endpoints answered;
none edited): always-actions guards on `mr-marble` `Task.xml`, `Project.xml`, `Request.xml` (every subscreen's form-lists:
Task's EditRelated, EditTimeEntries, EditRequests, EditSource, EditWikiPages, EditUsers; Project's EditRepositories,
EditMilestones, EditUsers, ProjectSummary, MilestoneSummary, ProjectTimeEntries, EditWikiPages, ProjectProgressReport;
Request's EditRequest, EditWikiPages, EditRequestItems, EditTasks, EditUsers), `Party/EditParty.xml`,
`Supplier/EditSupplier.xml`, `Customer/EditCustomer.xml`, and `tools` `System/Llm.xml`. Screen `<actions>` guards with
form-lists (the same refusal now): mr-marble Accounting `EditTransaction`, `EditTimePeriod`, `ViewPeriodGlAccounts`,
`EditPayment`, `EditFinancialAccount`, `EditGlAccount`, `Reports/SalesSummary`, `EditInvoice`, `EditBudget`; Party
`EditParty`, `FinancialInfo`, `PaymentMethodChecks`, `PaymentMethodFiles`, `PaymentMethodTrans`; Catalog `EditCategory`,
`EditProduct`, `EditFeature`; Return `AddOrderItems`, `EditReturnItems`; Shipping `PackPackages`, `PackItems`,
`PackSummary`; Shipment `ReceivePurchase`; Customer `EditCustomer`; mr-boss `Sales/Reports/SalesSummary`. mr-mantle has none.

**Tests.** `moqui-core` `screen::tests::always_errors` (fixture screens written by the test):
`an_always_actions_error_refuses_the_actions_requests` (a plain screen's rows, a server-static screen's rows and package,
a screen's own actions error, `scanResolve`; each allowed request still answers),
`an_always_actions_error_stops_the_render_in_every_mode`, `a_screen_actions_guard_refuses_the_rows_of_a_list_with_its_own_find`.

## Find one by the whole primary key

Batch `fw5` applied a map's other fields beside the whole primary key (`condition({...})` was to be a scope check);
batch `fw6` took that back to Java's rule after the final gate: framework code passes a key map with more in it
(`ConfigurationConnections.js` `writeCheck`: `write(CHECK, Object.assign(key, fields), !one(CHECK, key))`, where the
assign runs first, so `one` found nothing and the create failed as a duplicate; AdminConnectionServices, the Maps
connection specs, Mantle's GatewayConnections and SmsSends, BOSS's AdminRelays). An equality set on its own
(`condition(field, value)`, a `field-map`) has always been kept beside the key, with or without the cache: a scope check
is written so (JS-Core-API, EntityFind). Test `script::actions::tests::a_find_one_by_key_applies_the_equalities_set_on_their_own`.

## Round 2 browser check

Batch `r2bfw`, Dec 9, 2026: what the orchestrator's check of Marble's lead screens in `/qapps/marble` at 1440×900, as
non-ADMIN demo users, found in the framework.

- **A day-old client after an upgrade** (`Footer.html.fancy`, `MoquiLib.js`). The status bar's `shortcuts` reached Order
  Detail's root div as a plain attribute and no `recentRecord` went out because the browser ran a WebrootVue.qvt.js of a
  day before (its `m-status-bar` had no `shortcuts` prop, its shell no `noteRecentRecord`), while the style sheet was
  current: the header's scripts and style sheets carry the server's `?v=` (`getResourceDistinctValue`, the start), the
  footer's (the qvt client and its libraries) did not, and an unversioned file is `max-age=86400`, which a browser serves
  from its cache without asking. The footer's paths of this server now carry it too (and so the long `immutable` cache of
  a versioned file), and `moqui.loadScript` and `loadStylesheet` give a later load (WebrootCode.js, WebrootMap.js) the
  page's version (`moqui.assetVersion`, read from MoquiLib.js's own script element; `versionedAsset`). The macros, the
  prop and the client's recent-record post were right; tests now hold each (below).
- **Compact fields** (`WebrootVue.qvt.css`). Compact set the control to 32 px and the labeled native's padding to 12 px
  over Quasar's dense sizes, so a drop-down (auto-height: the label's room is the control-container's padding, and the
  native has a 24–40 px minimum) drew its chosen option under the box, and a text's or a date's value ran into the
  floated label. A labeled field is now 34 px: the label at 2 px, scaled to 0.8 (no translate), the value on an 18 px
  line under it at 14 px, the same for a select's container and a text area's; an unlabeled one (a list row editor) 32 px
  with its value centered. A single select keeps its chosen option and its search input on one line (the option cut
  with Quasar's ellipsis), which in Order Detail's line row had pushed the input to a second line (52 px). A field that
  grows (chips, a text area) keeps its minimum. A labeled field is at least 6rem wide, so "Quantity" over a
  five-character input is whole.
- **One-line list rows under compact** (`WebrootVue.qvt.css`, `moqui.clippedCell`). A form-list cell of text is a grid of
  `minmax(0, max-content)` columns side by side (the widget, and the `&nbsp;` a conditional field writes beside a link,
  which as a grid row had made Find Order's customer cells two lines), so it has no min-content width: its text stays on
  one line, the columns share the width and a long text is clipped with an ellipsis; the pointer over a clipped one sets
  its title to the whole text (and takes it off when it is no longer clipped). A number (right aligned, or a number
  field's display) is never cut (the invoice line's Total showed "5,600…."), nor a cell of buttons or inputs, each on one
  line; a field styled `m-wrap` (new, or the existing `m-wrap-anywhere`) or a `pre` wraps as it did.
- **A focus-field far down** (`m-form`, `m-form-link`). The field a form's `focus-field` puts the cursor in as a screen
  is drawn is focused with `preventScroll`, so Order Detail's entry row no longer takes the page down to the lines; the
  screen's keys already act from the placed field. In a dialog or a dynamic container, or after the form's own submit,
  it is scrolled to as before. (Quasar's select needs nothing more: its search input is the element focused.)
- **Another form's focus-field after a submit** (`formFocus.navigate`, `formFocus.quiet`; from the Marble worker). On
  Shipment Detail a post answered with the same screen let every form with a `focus-field` take the cursor, the last
  drawn (Pack Item's required Product) winning. `setUrl` took only the exact address for "the screen again"; a
  transition's `url="."` answers with the screen's own parameters, which need not be the address's (the posted fields
  that are screen parameters), so it counted as another screen and cleared the submitted form. The same path while a
  submit waits is now the screen again: only the submitted form focuses. And a field a form focused itself, left
  without input, has its validation reset after Quasar's blur check, so a required field the user never typed in does
  not say Required when the cursor leaves it (its rules still run on submit).
- **Empty home widgets** (`home_widgets.rs`). A `saved-find-pins` or `recent-records` with a title says "None yet" beside
  it while its list is empty, rather than a heading over nothing; the title and links of either are a wrapping line with
  gaps (`.m-home-pins`, `.m-home-recent`), as the links ran together.

**Tests.** Page specs (`moqui test-client webroot --offline`): `WebrootVue.qvt.fields` "compact fields keep their value
inside the box under the label, and a list row is one line" (fails on the old CSS: the description's label over its
value, the select's option under the box; and without the select's nowrap, a row editor's drop-down two lines high);
`WebrootVue.qvt.entry` "opening a record screen with a context posts its record once to recentRecord" (the shell's own
watcher and method in a Vue app), and the focus-field feature with its entry row below the first screen (the page stays
at its top; fails with a plain `focus()`) and a required field that lost the cursor without a Required (fails without
`quiet`); `WebrootVue.qvt` the shell's `setUrl` to the same path at other parameters after a submit (only that form
focuses; another screen lets all); `MoquiLib` "a script or style sheet of this server loaded later gets the page's ?v=".
The status bar's keys in a page were already held by the entry spec's first feature. `moqui-core`:
`screen::tests::forms::the_footer_scripts_and_style_sheets_carry_the_server_version`, the static status-bar test now
asserts `shortcuts`, the `home_widgets` unit test the "None yet" line; framework spec `HomeWidgets` an empty widget's line
in the terminal's render (a pins widget of nothing added to `HomeDash.xml`).

**Run.** `cargo lint`, `cargo lint-min` clean; `cargo test -p moqui-core --lib screen::` 592 passed, no golden changed;
`moqui test-client webroot --offline` 701 passed (webroot 71.5 s of feature time on the debug build on a loaded machine,
over its 53 s budget but under the 1.5× failure line; the features added here take about 1.2 s); framework spec
`HomeWidgets` 5 passed. Checked on a worktree runtime with Mantle's demo data (debug build, as `marble.full`, 1440×900,
compact): Edit Invoice's 15 fields and Order Detail's 12 (Shipping Address, Shipment Method, the line row and the add
row) each with its value inside its box and under a whole label; Find Order and Find Asset rows 25 px, one line, long
names cut with a title on hover, totals whole; Order Detail opens at its top with the cursor in the line row's Product,
its status bar's Approve carrying `a` (pressing it asks the confirmation), and posts its record to `recentRecord`, which
the home's Recent then lists; the home's My finds says None yet.

**Left.**

- A file served without a version (a screen's own `.js` or `.css` beside it, an image) is still `max-age=86400` and may
  be a day old after an upgrade; the `?v=` covers the shell's scripts and style sheets and what `loadScript` loads.
- A file `loadScript` loads later carries the client's version, not its own, so it is revalidated on each load (a 304)
  rather than kept a year.

**After review** (same batch).

- **Content versions** (`static_files::content_version`, `sri.assetVersion`). A page's `?v=` was the server's start: every
  restart invalidated every file, nodes of a cluster disagreed, and a file edited while the server ran kept its URL. A
  link's `?v=` is now its file's content version, the first 16 hex digits of its SHA-256, kept per location while its size
  and time hold (`DIGESTS`, which `asked_version` reads too, so a 900 KB client is not hashed on each request). Only a `v`
  that names the file's content (that version or the whole digest) is kept a year `immutable`; any other has the day's
  cache. Header.html.fancy and Footer.html.fancy use `sri.assetVersion(path)`; a file missing has no `?v=`. A later
  `loadScript` takes the client's version (`moqui.pageAssetVersion`), so its URL changes with each release; the server
  gives it the day's cache.
- **The service worker** (`sw.js`, cache `moqui-shell-v3`) keeps a `?v=` file only when the answer is `immutable` (its `v`
  names its content), and a new version of a file drops its copies under other `v`s (`otherVersions`).
- **"The screen again" is the server's word.** A `url="."` answer says `screenAgain: true` (`send_json_redirect`); the
  form's submit records it and only the first navigation after it is the screen again (`formFocus.navigate`). A copy
  landing on another record at the same path, or a record walk within the 15 s, is another screen.
- **Quiet blur without hiding a submit's errors.** This Quasar validates a field on every blur (the focused watcher), as a
  debounced timeout set after its own focus-out timeout; `formFocus.quiet` resets the field in a timeout set within a
  timeout from the blur, which falls between the two, so the validation is cancelled before it shows. A submit (the
  form's submit event: Enter, a tap on Submit) or an error already shown ends it.
- **One-line cells** apply only to a cell of one widget (`:has(> :only-child)`): stacked blocks stay stacked. On a touch
  screen a tap on a clipped text that is not a link opens it whole (`moqui.clippedTap`, `m-clip-open`). The mouseover
  listener returns at once outside compact and a list's body. `min-width:6rem` leaves a list header's filters alone.
  `m-wrap` is in Practices-App-Dev, Lists.
- The recent-record check moved into the `m-screen-context` page test (no page of its own).

Tests: `screen::tests::tui` `only_a_dot_url_answer_is_the_screen_again` and `screenAgain` on the dot answer;
`screen::tests::files` the day's cache for a `v` that names no content and the year for the content version;
`screen::tests::forms::the_footer_scripts_and_style_sheets_carry_their_content_version` (a file changed in place gets a
new link); `gate3` `static_files_are_served_...` (run alone); page specs: the entry spec's submit-then-blur keeps
Required, `WebrootVue.qvt` setUrl after a `screenAgain` submit and after another answer at the same path,
`WebrootServiceWorker` `keepableFor` and `otherVersions`, `MoquiLib` `pageAssetVersion`, the fields spec's stacked cell
and touch tap. Typegen golden rewritten (`sri.assetVersion`).

**Second review.** A `v` that names no content of the file had the conf's day: in a rolling deploy a new page's
`?v=<new>` answered by an old node kept the old bytes a day. `static_files::asked_version` now says `None`, `Own` or
`Other`, and an `Other` (also a file `loadScript` loads with the client's version, and a `.qvue` source) is answered
`no-cache` with its `ETag`, so the browser asks again each time and gets a 304 while the bytes are the same. Tests:
`screen::tests::files` (a mismatched `v`, also on a `.min.` file, is `no-cache` with an `ETag`), gate3's static test.

## Round 3 finishing

Batch `r3fin`, Dec 10, 2026: the palette's Recent from the server, `m-form-list`'s grid roles, and the Left lists checked.

- **The palette's Recent** reads the server's recent records, so the palette, the home's `recent-records` and the terminal
  agree across tabs and sessions. `/apps/recentRecords` (apps.xml, beside `recentRecord`) answers
  `HomeServices.get#ShellRecentRecords`: the user's records in every app under the apps root (the transition's own screen),
  newest first (15), each checked by `visible` as `get#RecentRecords` checks it, with its app's root as the screen root, so
  the two share `moqui.home.recent.visible`. The app's root is the apps root's subscreen of that name, read with the new
  `ec.screen.pathLocation(root, path)` (the definitions on the path only; kept 10 minutes in `moqui.home.pin.paths`):
  `getScreenInfoList(apps, 1)` walks every screen of every app and took 11 s cold on the debug build. Fast opening: the
  browser asks 3 s after its shell data and again as the palette opens once the answer is a minute old
  (`shellPalette.recentDue`), in the background, showing what it has; the terminal asks as its palette opens, the same
  way. While the answer is fresh an open asks nothing, and the server's checks are kept a minute, so no screen is rendered
  on each open. A record the tab or session shows goes first at once (`recentNoted`; the terminal's `note_recent_record`),
  and the record of the screen shown is left out, as the history leaves out the screen shown. With no answer yet or an
  empty one, Recent is the history (the browser's page history, the terminal's screens gone to). Rows: the record's title
  under its app's title, to its screen with its parameters (the browser's keep the record's entity and id for Assist's @).
- **`m-form-list` grid roles.** `role="grid"`, `rowgroup`, `row` on its own parts (head, rows, sub rows, the empty row),
  `columnheader`/`gridcell` on its selection cells, `aria-selected` on the data rows (kept by `listKeys.mark` as for the
  macros' lists); the `.qvue`'s slot cells get theirs after each draw (`listKeys.cellRoles`: a child of a row with no role,
  a `th` or a cell of the head's row `columnheader`, else `gridcell`). A header find form (the `headerForm` slot) sits in the
  head outside its row and has no role; a slot's bare text cannot have one.
- **Left lists.** Removed as done: Marble's letters (33 Marble screens carry `shortcut`s on the confirmed scheme), Marble's
  order header as display text and Marble's adoption (r2adopt), the narrow box's toolbar row (it is the screen's
  `box-toolbar`, which wraps and clips), and this batch's two. Kept: the button menu's item keys, the terminal's walk from
  peek and palette rows, Caps Lock in the terminal, the overlay fold, and the two cache items (a file served without a
  version; a later `loadScript` file revalidated with a 304, which is how it works now, not done).

**Files.** `HomeServices.{xml,js}`, `webroot/screen/webroot/apps.xml`; `crates/moqui-core/src/script/host/screen.rs`
(`pathLocation`), `moqui-host.d.ts` and its golden, `docs/dev/JS-Core-API.md`; `WebrootVue.qvt.js` (`shellPalette.recentRows`,
`recentDue`, `recentNoted`, `loadRecentRecords`, `paletteRecent`, `noteRecentRecord`, `m-form-list`, `listKeys.cellRoles`)
and `WebrootVue.qvt.render.js`; `crates/moqui-tui/src/{state.rs,session/mod.rs,session/shell.rs}`. Docs
`docs/ui/Qvt-Client.md` (The palette's Recent, A list's row keys), `docs/ui/TUI.md`.

**Tests.** Framework spec `HomeWidgets` (the recent feature lists the same records under a fixture apps root,
`test/screen/HomeApps.xml`, an app not under it none, and `pathLocation`'s app root, unknown name, transition and named
screen). `moqui-tui` `tests/shell.rs` `the_palettes_recent_is_the_servers_records_else_the_screens_gone_to`. Webroot page
tests: `WebrootVue.qvt.shell.page.js` "the palette's Recent ..." (rows, the current record left out, the fallback, the
minute, noted first), `WebrootVue.qvt.page.js` (the m-screen-context test: one ask a minute, the answer taken, a record
shown first), `WebrootVue.qvt.entry.spec.js` first feature (an `m-form-list` in real Vue and Quasar: the roles of its parts
and its slot cells, `aria-selected` moving with ArrowDown).

**Run.** `cargo lint` and `cargo lint-min` clean; `cargo test -p moqui-tui` all passed (`tests/shell.rs` 28);
`cargo test -p moqui-devkit --lib` 328 passed (typegen golden rewritten); `cargo test -p moqui-core --lib script::host` 20
passed and `client_components_are_precompiled` (rewritten for `m-form-list`); framework spec `HomeWidgets` 5 passed (debug
build); `moqui test-client webroot --offline` 702 passed, webroot 71.5 s of feature time, as before this batch (over its
53 s budget; the features added here are pure page tests and checks on an existing page). Measured on the debug build with
the whole runtime: `pathLocation` of an app 17 ms; `getScreenInfoList(apps, 1)` 11.4 s cold. Prettier was not run (not
installed in this checkout).

**After review** (same batch).

- **Asked as the palette opens.** The browser no longer asks 3 s after every shell load: it asks as the palette opens (once the
  answer is a minute old), and a page asks after its shell data only once the palette has been opened in the browser session
  (`shellPalette.recentUsed`, `sessionStorage`). An answer that comes while the palette is open is shown from its next
  opening (`recentPending`; the terminal's `recent_pending`), so no row moves under the user; until an answer, Recent is the
  history. `get#ShellRecentRecords` is `transaction="ignore"`: each check renders in a transaction it rolls back, so a listing
  holds none open.
- **The kept checks.** A check the listing's 3 s cut short after a level rendered is kept as not shown for the minute (a slow
  screen is not rendered on every listing); one cut short before any level rendered is not kept. The key has the active
  organization.
- **`pathLocation`** follows a `no-sub-path` wrapper (the screen of the path's last name is at the walked path's length,
  `minimal_path`, the wrapper's name included); a path that does not resolve is logged; documented as resolving the path as a
  request does, which may evaluate a `conditional-default`.
- **`m-form-list` ARIA.** The header find form is before the grid, not in its head's rowgroup. With `selection` the grid is
  `aria-multiselectable`, the checked rows are `aria-selected` and the row the keys act on is `aria-current`
  (`listKeys.mark` leaves `aria-selected` alone in such a grid). Space on a row (`listKeys.select`) now gives the focus back to
  the row: the check box's click took it, and the Space's keyup on the check box (Quasar's own key) unchecked it again, so in
  a real browser Space checked nothing (the synthetic tests did not see it). The macros' lists keep `aria-selected` on the
  keys' row: marking their checked rows needs the three renderers and their goldens, left (Left).
- Tests: `HomeWidgets` "/apps/recentRecords answers 401 without a user, and the user's records of the apps under the root it
  is on" (the gallery's Detail of an enumeration, through the transition from the webroot) and `pathLocation` through a
  `no-sub-path` wrapper (fixture `HomeWrap.xml`); the entry spec's m-form-list check now has a header form, a list with and one
  without selection, and Space pressed on a row; the page tests the session flag and an answer kept for the next opening; the
  terminal test opens the palette twice.

Run: `cargo lint`, `cargo lint-min` clean; `moqui-tui` all passed; `moqui-devkit --lib` 328; `moqui-core` `script::host` 20 and
the precompiled components; `HomeWidgets` 6 passed; `moqui test-client webroot --offline` 702 passed (webroot 72.9 s).

**Left.** None: the macros' lists with `row-selection` mark their checked rows (Round 3 tail, below).

## Round 3: lists by width

Batch `r3cols`, Dec 10, 2026: the browser client's lists choose their columns by width and wrap their text, the user's two
asks after the round 2 browser check (Marble MR-Upgrade §5.3: "a narrower set covers windows under 1280 px"). Docs:
[Qvt-Client, Lists by width](../../docs/ui/Qvt-Client.md#lists-by-width), Practices-App-Dev Lists, XSD `form-list field@priority`.

- **Columns by width, not named sets.** A form-list `field` takes `priority` (1 kept longest; a column of several fields the
  smallest of theirs). The client (`moqui.listColumns`, the directive `v-m-columns` that ScreenQvt.js writes on the grid and
  `m-static-form-list` adds to its own) fits the columns to the list's box (a ResizeObserver): the largest number goes first,
  of one number the rightmost, and they come back as it widens (24 px of slack against a scroll bar's flip). A fit by the
  list's own width, not breakpoints, so a narrow list in a wide window, a list beside peek and a short list all get it right,
  and a list that fits loses nothing. Named sets per breakpoint were not chosen: each list would need several, and they would
  go stale as columns are added.
- **A default that needs no declaration.** The first column 1 (never out); buttons, inputs, numbers, statuses and chips 2;
  then by the column's measured width on one line: up to 10rem (ids, dates, codes, short names) 3, up to 20rem 4, longer text
  5. A column needs its one-line width, a wrapping one half that (at least 10rem and its longest word), so a long name takes a
  second line before a column goes. Every list has this today; Marble adds `priority` where the default is wrong (a find's
  party is a `priority="2"`). Measured once per rows drawn (two layouts, written for every list waiting before any is read),
  planned again on a resize without measuring.
- **The user's choice wins**: width leaves out only of the columns drawn, and those are the user's (select-columns, a saved
  find) when the user chose; `m-static-form-list` takes the priorities by field and reads them over the user's columns.
- **Hidden values stay reachable** through the header's `+n` control (its title names the columns left out): a click shows
  every column, the list scrolling sideways, and `−n` fits them again. Chosen over a row tooltip (no touch, no keyboard,
  one row at a time) and a row expansion (a div table cannot span a row, and it compares nothing): the values of every row
  are then side by side. The record (its link, peek) shows every value too.
- **Text wraps.** A list cell's text wraps in both densities; an id (`m-id`), a date (`m-date`, the value classes), an amount
  or number, a status word (`m-status`, new on a `display-entity` of `StatusItem` in the qvt, static and html macros; chips)
  and a button keep their line, neither wrapped nor cut. `m-wrap` lets such a field wrap. The round 2 one-line grid, its
  hover title and tap are gone for plain text: only a field styled `m-clip` (new, opt-in, for a free text in a dense list) is
  one line, at most 24rem, cut with an ellipsis, whole on hover (`moqui.clippedCell`) or a tap (`moqui.clippedTap`, which no
  longer took every row for a control because a row has a tabindex). Compact rows read as lines: cells on the baseline, 18 px
  lines, 24 px a row. Plain html keeps the same tokens on their line and wraps the rest, `m-clip` too.
- **Not fed by `priority`:** the terminal, which lays out every column in order and scrolls a wide list (Shift+Right), so its
  order matches the titles; plain html, whose table scrolls; `m-form-list` (a `.qvue`'s list, which r3fin was changing).

**Files.** `WebrootVue.qvt.js` (`moqui.listColumns`, `qvt.columnsDirective` registered in `qvt.start`, `m-static-form-list`
`columnPriorities` and `columnPriorityList`, the m-clip hover and tap), `WebrootPublic.qvt.js` (the directive),
`WebrootVue.qvt.css` (the list cells, the measure and `m-col-off` classes, `m-cols-more`, the compact rows), `moqui-html.css`;
`ScreenQvt.js` (`v-m-columns`, a field's `priority`, `m-sel` on the selection header, `m-status`), `ScreenQvtStatic.js`
(`:column-priorities`, `m-status`, `m-date`), `ScreenHtml.js` (`m-status`); `mr-xml-form.xsd`.

**Tests.** Page spec `WebrootVue.qvt.fields` "compact fields keep their value inside the box; a list's text wraps and its
columns fit its width" (rewritten from round 2's one-line feature, one page): at 1600 px nothing is left out and a long
name wraps while the date, total and status keep one line; at 1100 the m-clip note goes, `+1`; at 640 the date and facility
too, the customer (declared 2), status, total and button stay; the control shows all and fits again; at 2400 every column is
back and the names are one line; m-clip's hover title and tap; an `m-wrap` date wraps. `WebrootVue.qvt.static` page: the
column picker test's `columnPriorityList` over the user's columns (`[4, 2]`, fixture `Static/Items.xml` with priorities).

**Checked live** (debug build, a worktree runtime with every data type loaded, `127.0.0.1:18443`, as `marble.full`, compact,
the built-in browser). Find Order: nothing left out at 1440 and 1280 (the party and facility names wrap to two lines), the
facility out at 1024 (`+1`). Find Asset (Available queue): Lot out at 1440, Product and Lot at 1280, Product, Owner Party
and Lot at 1024. Find Shipment: nothing out at 1440, Customer / Supplier, Ship Method and Picklist at 1024. Find Task: Name
and Assigned out at 1440 and 1280, Resolution, Parent and Last Updated too at 1024. No list overflowed its box; the control
showed every column (the list scrolling) and fitted them again; status words, totals and dates stayed on one line. Plain html
Find Order keeps its statuses and totals on one line. Fixed while checking: the selection column's width was not counted (Find
Task overflowed by 12 px), the control's title read the sort icons' names, and a density change now measures the lists again.

**For Marble**: with the defaults after review (below) Find Asset's Product, Find Shipment's Customer / Supplier and Find
Task's Name stay at every width checked; no explicit priority is needed for them.

**Left.** A list without a header row is not fitted (`m-form-list` is, since Round 3 tail). The `+n` cell
stands in the header row only, so the body rows' separators stop short of it. The column a list leaves out is chosen again
on each page load (`_mColsAll`, the shown-all state, is kept on the grid element, not across loads).

**Run.** `cargo lint`, `cargo lint-min` clean; `cargo test -p moqui-core --lib screen::` 593 passed (goldens rewritten and
read: `v-m-columns` on each merged grid, `[0,0,0,0,0,0,5]` for the cells fixture's note, `m-sel` on the selection header,
`:column-priorities` on the static lists); `moqui test-client webroot --offline` 701 features, all passing after the start
page's app stub got `directive` (75 s of feature time on the debug build on a loaded machine, as round 2's 71.5 s, over the
53 s budget, under the 1.5× line; the rewritten fields feature takes 0.8 s). Prettier is not installed in this checkout and
was not run.

**After review** (same batch).

- **Defaults:** a column whose data rows hold a link (`a[href]`, `m-link-text`) is 2, and the first column of wrapping text
  after the first (a name) is 2; the width tiers 3 to 5 are for the rest (`listColumns.priorities`). A declared priority wins on
  the first column too. What a column holds is read from data rows, not add rows or the total row.
- **Filters:** a column one of whose fields has a find parameter (the value, `_from`, `_thru`, `_period`, `_pdate`, in the
  page's address or the list's `data-list-query`) is never left out; the directive's value is now `{fields, priorities}` and
  the static list takes `column-names` for its template's columns. With that rule a hidden column never filters, so the `+n`
  control needs no filter flag.
- **Dialogs:** widths are layout widths (`offsetWidth`), which a dialog's opening scale does not change.
- **Content-sized boxes:** the room is read with the grid as wide as it could be (`m-cols-probe`), its container's inner width
  (a dialog card's max-width), capped by the box that keeps its width: the container, or the box above the highest one that
  follows its content (inline, table cell, float, `col-auto`). Both are observed.
- **Scroll:** the probe and a measure put back the scroll places around the lists (the page's, a shown-all list's sideways).
- **Cost and the control:** a fit that leaves the room, the rows and what is left out unchanged writes nothing; the measure's
  text signature leaves the control out; the control is kept the head's last cell; when it goes with the focus, the focus goes to
  the head row. `m-status` matches `StatusItem` by its short name too.
- **Compact rows:** a row's dense buttons are 20 px on the text's line (Quasar's 2 px margins off), so a row with a checkbox and
  a button is 24 px.
- **Lint:** `moqui lint --screens` lists a `priority` on a field outside a form-list, or one that is not a positive integer, with
  the attributes the XSD does not define (`screen_lint::scan_list_priorities`).

Tests: the static page's pure test of `priorities`, `needOf`, `plan` and `filters`, and `columnsInfo` over the user's columns;
the fields feature's list has a selection column, a filter that keeps the date, a one-line row that stays 24 px at three widths,
the shown-all scroll kept across a measure, and a list in a `col-auto` that gets its columns back as its row widens and measures
the same under `scale(0.01)`; `moqui-devkit` `screen_lint::tests::a_field_priority_is_a_form_list_fields_positive_integer`;
`moqui-core` the status board test asserts `m-status`, and the cells fixture's date display (`m-date` in the static golden).
Checked live again at 1440, 1280 and 1024: Find Asset leaves out Lot, then Owner Party and Lot, then Location, Received Date,
Owner Party, Lot and Asset Type, Product kept; Find Shipment leaves out Est. Ship, Est. Arrival and Ship Method at 1280 (Dir and
Picklist too at 1024), Customer / Supplier kept; Find Task leaves out Purpose, Resolution and Last Updated at 1280 (Due Date, Est,
Rem and Actual too at 1024), Name kept; no list overflowed.

Run after review: `cargo lint`, `cargo lint-min` clean; `cargo test -p moqui-core --lib screen::` 593 passed (goldens rewritten
and read: the directive's `{fields, priorities}`, the static `:column-names`, the cells fixture's `dueOn` with `m-date`);
`cargo test -p moqui-devkit --lib screen_lint` 26 passed; `moqui test-client webroot --offline` 702 passed, 74.1 s of feature
time (the lints building beside it).

## Round 3 tail

Batch `r3tail`, Dec 10, 2026, after both round 3 batches merged.

- **`m-form-list` fits its columns** (`v-m-columns` on its grid, the directive registered on the component, so a page that
  registers only it fits too; its selection header was already `m-sel`). Its cells are a `.qvue`'s slots, which declare no
  priority and name no fields: the defaults decide and no filter keeps a column.
- **Selection in the macros' lists.** `ScreenQvt.js`, `ScreenQvtStatic.js` and `m-static-form-list`, with `row-selection`, write
  the grid `aria-multiselectable`, each row's `aria-selected` bound to its check box (`formProps.checkboxStates[i]` in the merged
  list, `mqSel.checkboxStates[rowIndex]` in the static template, `sel.checkboxStates` in the component) and the first row
  `aria-current`, which `listKeys.mark` then moves, as r3fin did for `m-form-list`.

Tests: the fields page's m-form-list with selection (narrow, its text column goes with the `+n` control; widened, it is back);
the static Parity test finds its grid by `aria-multiselectable`; goldens rewritten (gated, extras, Parity). Run: `cargo lint-min`
clean; `cargo lint` fails only on `crates/moqui-ml/src/device.rs:308` (an unused `objc2_metal::MTLDevice` import from master's
`ffa34774f`, not this batch's); `cargo test -p moqui-core --lib screen::` 593 passed; `moqui test-client webroot --offline` 703
passed, 75.6 s of feature time.
