# MR Upgrade: the framework track

The framework needs of [Marble's upgrade](../runtime/components/addon/mr-marble/plan/MR-Upgrade.md#57-framework-needs)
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

- Marble's letters (MR-Upgrade §5.4): the assignment is Marble's, one letter an action across records, avoiding
  `RESERVED`. `[` and `]` are reserved for F5.
- No browser-only check that a screen's keys are unique across an app; the lint checks one file's scopes.
- The agent mode's text view (`ui/agent.rs`) does not list the screen's keys; F10's menu does.
- A shortcut on an item of a button menu acts in the browser only while the menu is open, since Quasar renders a closed
  menu's items nowhere; the terminal matches that (the item's key acts in the menu and in F10).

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

- Across pages: at a page's edge the next page of the find could be asked for (the browser would need the list's rows
  without rendering the screen; the terminal could load the list screen's next page as a model). Not built.
- The walk starts only from a click (browser) or a row open (terminal) on a list: peek's Open full and the palette's
  record codes start none.
- The terminal's agent mode (`ui/agent.rs`) does not offer `[`/`]`.
- Marble's order header still needs its fields as `display` in a `form-single` (or `field-row`s) to get the columns.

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

- No grid roles on the div tables: a focused row is a focusable group without `role="row"` (and so no `aria-selected`).
- No "nothing to open" message in the browser (the terminal has one).
- A form-list's `focus-field` and the focus of its add row after a save (above).
- A keep-open dialog's reopen after the page reloads shows the dialog's open transition again (a short flicker).
