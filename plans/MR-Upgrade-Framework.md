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
