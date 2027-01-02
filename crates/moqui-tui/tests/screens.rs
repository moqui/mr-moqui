/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

//! The Revue view through its real draw pipeline: the Gallery fixtures at 72x24, 100x40 and 180x50 (and an ASCII,
//! monochrome set), the frame, the overlays, and drawing that follows the keys.
//!
//! `UPDATE_GOLDEN=1` rewrites `tests/snapshots/`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use moqui_tui::render_text;
use moqui_tui::{
    gallery_link, AdminSetup, Agent, AppView, FakeLink, Key, KeyPress, MenuItem, Mouse, MouseKind, Role, ScreenLink,
    ScreenModel, Session, ShellInfo, Target, Theme, TransitionOutcome, GALLERY_DETAIL_PATH, GALLERY_LIST_PATH,
};
use revue::layout::Rect;
use revue::render::{Buffer, Modifier};
use revue::style::Color;
use revue::widget::{RenderContext, View};

#[test]
fn section_and_dialog_titles_use_text_colors_instead_of_border_colors() {
    let model = ScreenModel::from_json(
        r#"{ "v": 1, "screen": { "path": "/titles", "title": "Titles" }, "c": [
          { "t": "box", "id": "section", "title": "Section heading", "c": [ { "t": "text", "text": "Content" } ] }
        ] }"#,
    )
    .unwrap();
    for dark in [false, true] {
        let theme = Theme::built_in(dark);
        let rgb = theme.color(Role::Text).unwrap();
        let text_color = Some(Color::rgb(rgb.0, rgb.1, rgb.2));
        let mut view = view_of(model.clone(), FakeLink::from_json(&[]).unwrap());
        view.set_theme(theme);
        for title in ["Section heading", "Keys"] {
            if title == "Keys" {
                press(&mut view, Key::F(1));
            }
            let mut buffer = Buffer::new(100, 40);
            view.render(&mut RenderContext::new(&mut buffer, Rect::new(0, 0, 100, 40)));
            let location = (0..40).find_map(|y| {
                let line: String = (0..100).map(|x| buffer.get(x, y).unwrap().symbol).collect();
                line.find(title).map(|at| (line[..at].chars().count() as u16, y))
            });
            let (x, y) = location.expect("the section or dialog title is visible");
            for offset in 0..title.len() as u16 {
                let cell = buffer.get(x + offset, y).unwrap();
                assert_eq!(cell.fg, text_color, "{title}, dark={dark}");
                assert!(cell.modifier.contains(Modifier::BOLD), "{title} is a heading");
            }
        }
    }
}

fn press(view: &mut AppView, key: Key) -> bool {
    view.on_key(&KeyPress::plain(key))
}

fn view_of(model: ScreenModel, link: FakeLink) -> AppView {
    let mut view = AppView::new(model, link);
    view.set_clock("Tue 14:32");
    view
}

fn list_view() -> AppView {
    let link = gallery_link();
    let model = link.level(GALLERY_LIST_PATH, &BTreeMap::new()).unwrap();
    view_of(model, link)
}

fn ascii() -> Theme {
    Theme::detect(&|name| (name == "NO_COLOR").then(|| "1".to_string()), true, false)
}

#[test]
fn gallery_snapshots() {
    let link = gallery_link();
    for (name, path, width, height, plain) in [
        ("list-72x24", GALLERY_LIST_PATH, 72u16, 24u16, false),
        ("list-100x40", GALLERY_LIST_PATH, 100, 40, false),
        ("list-180x50", GALLERY_LIST_PATH, 180, 50, false),
        ("detail-72x24", GALLERY_DETAIL_PATH, 72, 24, false),
        ("detail-100x40", GALLERY_DETAIL_PATH, 100, 40, false),
        ("detail-180x50", GALLERY_DETAIL_PATH, 180, 50, false),
        ("list-100x40-ascii", GALLERY_LIST_PATH, 100, 40, true),
        ("detail-180x50-ascii", GALLERY_DETAIL_PATH, 180, 50, true),
    ] {
        let mut view = view_of(link.level(path, &BTreeMap::new()).unwrap(), link.clone());
        if plain {
            view.set_theme(ascii());
        }
        let text = view.screen_text(width, height);
        if plain {
            assert!(
                !text.contains('─') && !text.contains('▾') && !text.contains('≡'),
                "{name}: {text}"
            );
        }
        golden(name, &text);
    }
}

#[test]
fn a_painted_list_keeps_unicode_pages_and_gives_a_long_description_the_room_left() {
    let mut view = list_view();
    let wide = view.screen_text(180, 50);
    assert!(wide.contains("東京"), "{wide}");
    assert!(wide.contains("🎉"), "{wide}");
    // past the column cap while the screen has room
    assert!(wide.contains("Description text that should be capped 012345"), "{wide}");
    assert!(wide.contains("Rows 1–10 of 20 · Page 1/2"), "{wide}");
    // Labels with spaced leaders, as in the mockups.
    assert!(wide.contains("Type . . . . : ["), "{wide}");
    assert!(wide.contains("Description  : ["), "{wide}");
    for _ in 0..3 {
        press(&mut view, Key::Tab);
    }
    press(&mut view, Key::PageDown);
    let next = view.screen_text(180, 50);
    assert!(next.contains("ENUM_10"), "{next}");
    assert!(next.contains("Rows 11–20 of 20 · Page 2/2"), "{next}");
    // The list wider than 72 scrolls: the first column stays, the rest move, with the marks.
    let narrow = view.screen_text(72, 24);
    assert!(narrow.contains('▸'), "{narrow}");
    view.on_key(&KeyPress {
        key: Key::Right,
        shift: true,
        alt: false,
        ctrl: false,
    });
    let scrolled = view.screen_text(72, 24);
    assert!(scrolled.contains('◂'), "{scrolled}");
    assert!(scrolled.contains("ENUM_10"), "{scrolled}");
}

#[test]
fn numbered_list_links_and_hit_targets_stay_inside_their_split_pane() {
    let model = ScreenModel::from_json(
        r#"{"v":1,"screen":{"path":"/split","title":"Split"},"c":[
            {"t":"split","id":"Split","sideWidth":320,"c":[
                {"t":"region","id":"side","name":"side","c":[
                    {"t":"formList","id":"Links","name":"Links","rowSelection":{},
                     "columns":[{"title":"Contact"}],"rows":[
                        {"id":"a","cells":[{"t":"link","id":"a","text":"Alpha contact with a long description that must stay in its pane","url":"/a"}]},
                        {"id":"b","cells":[{"t":"link","id":"b","text":"Beta contact with a long description that must stay in its pane","url":"/b"}]}
                     ]}
                ]},
                {"t":"region","id":"main","name":"main","c":[
                    {"t":"text","text":"RIGHT_PANE_IS_PRESERVED"}
                ]}
            ]}
        ]}"#,
    )
    .unwrap();
    let mut view = view_of(model, FakeLink::from_json(&[]).unwrap());
    press(&mut view, Key::Char('#'));
    assert!(view.session().numbering());
    let mut buffer = Buffer::new(180, 40);
    view.render(&mut RenderContext::new(&mut buffer, Rect::new(0, 0, 180, 40)));
    let (main_x, main_y) = (0..40)
        .find_map(|y| {
            let line: String = (0..180).map(|x| buffer.get(x, y).unwrap().symbol).collect();
            line.find("RIGHT_PANE_IS_PRESERVED")
                .map(|at| (line[..at].chars().count() as u16, y))
        })
        .expect("the adjacent pane still paints after the side pane's clip is restored");
    let side_edge = main_x - 1;
    let side_x = side_edge - 40;
    for (offset, numbered_name) in [(2, "[1]Alpha"), (3, "[2]Beta")] {
        let y = main_y + offset;
        let inside: String = (side_x..side_edge).map(|x| buffer.get(x, y).unwrap().symbol).collect();
        assert!(inside.contains(numbered_name), "{inside}");
        assert!(matches!(view.target_at(side_x + 6, y), Some(Target::RowLink { list, .. }) if list == "Links"));
        for x in side_edge..main_x + 10 {
            let cell = buffer.get(x, y).unwrap();
            assert_eq!(cell.symbol, ' ', "list text crossed its pane at {x},{y}");
            assert!(
                !cell.modifier.contains(Modifier::UNDERLINE),
                "link underline crossed its pane at {x},{y}"
            );
            assert!(
                !matches!(view.target_at(x, y), Some(Target::RowLink { list, .. } | Target::ListRow { list, .. }) if list == "Links"),
                "list hit target crossed its pane at {x},{y}"
            );
        }
    }
}

#[test]
fn typing_shows_in_the_field_with_its_change_mark() {
    let mut view = list_view();
    press(&mut view, Key::Tab);
    for ch in "Enum".chars() {
        press(&mut view, Key::Char(ch));
    }
    let text = view.screen_text(100, 40);
    assert!(text.contains("[Enum"), "{text}");
    assert!(text.contains("]•"), "{text}");
}

const DIALOG_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/dialog", "title": "Dialog" },
  "c": [
    { "t": "dialog", "id": "New", "title": "New enumeration", "button": "New", "c": [
      { "t": "form", "id": "NewForm", "name": "NewForm", "transitionUrl": "/new", "c": [
        { "t": "field", "id": "NewForm.name", "name": "name", "title": "Name", "required": true,
          "w": { "kind": "textLine", "value": "" } },
        { "t": "field", "id": "NewForm.go", "name": "go", "title": "Create", "w": { "kind": "submit", "text": "Create" } }
      ]}
    ]}
  ]
}"#;

#[test]
fn an_open_dialog_and_a_validation_mark_are_on_the_frame() {
    let link = FakeLink::from_json(&[DIALOG_JSON]).unwrap();
    let mut view = view_of(ScreenModel::from_json(DIALOG_JSON).unwrap(), link);
    let closed = view.screen_text(100, 40);
    assert!(closed.contains("[ New… ]"), "{closed}");
    press(&mut view, Key::Enter);
    assert_eq!(view.session().dialogs_open(), ["New"]);
    assert_eq!(view.session().focus_id(), "NewForm.name");
    let dialog = view.screen_text(100, 40);
    assert!(dialog.contains("New enumeration"), "{dialog}");
    assert!(dialog.contains("* Name"), "{dialog}");
    golden("dialog-100x40", &dialog);
    press(&mut view, Key::Enter);
    assert_eq!(view.session().mark("NewForm.name"), Some("A value is required"));
    let marked = view.screen_text(100, 40);
    assert!(marked.contains("! A value is required"), "{marked}");
    assert!(marked.contains("]!"), "{marked}");
    golden("validation-100x40", &marked);
    // Esc closes the dialog; focus is back on its button.
    press(&mut view, Key::Escape);
    press(&mut view, Key::Escape);
    assert!(view.session().dialogs_open().is_empty());
    assert_eq!(view.session().focus_id(), "New");
}

/// A dialog with more rows than there is room for shows the one in focus, PgUp and PgDn and the wheel scroll it, and its frame
/// says there is more. The screen behind it stays where it was.
#[test]
fn a_dialog_higher_than_the_screen_scrolls_with_its_focus_by_page_and_by_the_wheel() {
    let fields: Vec<String> = (1..=30)
        .map(|n| {
            format!(
                r#"{{ "t": "field", "id": "F.f{n:02}", "name": "f{n:02}", "title": "Field {n:02}", "w": {{ "kind": "textLine", "value": "" }} }}"#
            )
        })
        .collect();
    let json = format!(
        r#"{{ "v": 1, "screen": {{ "path": "/long", "title": "Long" }}, "c": [
          {{ "t": "dialog", "id": "D", "title": "Many", "button": "Many", "c": [
            {{ "t": "form", "id": "F", "name": "F", "transitionUrl": "/save", "c": [{}] }} ] }},
          {{ "t": "dialog", "id": "T", "title": "Terms", "button": "Terms", "c": [
            {{ "t": "text", "id": "terms", "text": {} }} ] }} ] }}"#,
        fields.join(","),
        serde_json::to_string(&(1..=40).map(|n| format!("term {n:02}")).collect::<Vec<_>>().join("\n")).unwrap()
    );
    let link = FakeLink::from_json(&[json.as_str()]).unwrap();
    let mut view = view_of(ScreenModel::from_json(&json).unwrap(), link);
    view.screen_text(80, 24);
    press(&mut view, Key::Enter);
    let text = view.screen_text(80, 24);
    assert!(text.contains("Field 01  :") && !text.contains("Field 30  :"), "{text}");
    assert!(text.contains("▼") && !text.contains("▲"), "{text}");
    for _ in 0..29 {
        press(&mut view, Key::Tab);
    }
    assert_eq!(view.session().focus_id(), "F.f30");
    let text = view.screen_text(80, 24);
    assert!(text.contains("Field 30  :") && !text.contains("Field 01  :"), "{text}");
    assert!(text.contains("▲") && !text.contains("▼"), "{text}");
    // the wheel, then a key brings the focus back into view
    let wheel = Mouse::at(MouseKind::WheelUp, 30, 10);
    for _ in 0..20 {
        view.on_mouse(&wheel, Instant::now());
        view.screen_text(80, 24);
    }
    let text = view.screen_text(80, 24);
    assert!(text.contains("Field 01  :") && !text.contains("Field 30  :"), "{text}");
    press(&mut view, Key::End);
    assert!(view.screen_text(80, 24).contains("Field 30  :"));
    press(&mut view, Key::Escape);

    // a text with nothing to focus scrolls by page
    assert!(view.session_mut().focus_key("T"));
    press(&mut view, Key::Enter);
    let text = view.screen_text(80, 24);
    assert!(text.contains("term 01") && !text.contains("term 40"), "{text}");
    for _ in 0..3 {
        press(&mut view, Key::PageDown);
        view.screen_text(80, 24);
    }
    let text = view.screen_text(80, 24);
    assert!(text.contains("term 40") && !text.contains("term 01"), "{text}");
    press(&mut view, Key::PageUp);
    let text = view.screen_text(80, 24);
    assert!(text.contains("term 20") && !text.contains("term 40"), "{text}");
    // opened again it starts at its top
    press(&mut view, Key::Escape);
    view.screen_text(80, 24);
    assert!(view.session_mut().focus_key("T"));
    press(&mut view, Key::Enter);
    assert!(view.screen_text(80, 24).contains("term 01"));
}

/// A dialog that closes leaves the focus at what opened it, in the dialog under it as on the screen.
#[test]
fn a_closed_dialog_leaves_the_focus_at_what_opened_it() {
    let json = r#"{ "v": 1, "screen": { "path": "/nest", "title": "Nest" }, "c": [
      { "t": "link", "id": "first", "text": "First", "url": "/first" },
      { "t": "dialog", "id": "Outer", "title": "Outer", "button": "Outer", "c": [
        { "t": "link", "id": "inFirst", "text": "In first", "url": "/second" },
        { "t": "dialog", "id": "Inner", "title": "Inner", "button": "Inner", "c": [
          { "t": "link", "id": "deep", "text": "Deep", "url": "/third" } ] } ] } ] }"#;
    let link = FakeLink::from_json(&[json]).unwrap();
    let mut view = view_of(ScreenModel::from_json(json).unwrap(), link);
    for round in 0..2 {
        assert!(view.session_mut().focus_key("Outer"));
        press(&mut view, Key::Enter);
        assert_eq!(view.session().focus_id(), "inFirst", "{round}");
        assert!(view.session_mut().focus_key("Inner"));
        press(&mut view, Key::Enter);
        assert_eq!(view.session().focus_id(), "deep");
        press(&mut view, Key::Escape);
        assert_eq!(view.session().focus_id(), "Inner");
        press(&mut view, Key::Escape);
        assert_eq!(view.session().focus_id(), "Outer");
    }
}

fn menu() -> Vec<MenuItem> {
    vec![MenuItem {
        title: "Gallery".to_string(),
        url: "/Gallery".to_string(),
        children: vec![
            MenuItem {
                title: "List".to_string(),
                url: GALLERY_LIST_PATH.to_string(),
                children: Vec::new(),
                disabled: false,
                group: String::new(),
            },
            MenuItem {
                title: "Detail".to_string(),
                url: GALLERY_DETAIL_PATH.to_string(),
                children: Vec::new(),
                disabled: false,
                group: String::new(),
            },
        ],
        disabled: false,
        group: String::new(),
    }]
}

#[test]
fn the_drawer_docks_when_wide_and_f9_shows_and_focuses_it() {
    let mut view = list_view();
    view.session_mut().set_menu(menu());
    let wide = view.screen_text(180, 40);
    assert!(wide.contains("▾ Gallery"), "{wide}");
    // the screen shown has a mark that is not a disclosure one, and Home is the link to all the apps
    assert!(wide.contains("• List"), "{wide}");
    assert!(wide.contains("◂ Home"), "{wide}");
    assert!(wide.contains("┬"), "{wide}");
    let narrow = view.screen_text(100, 40);
    assert!(narrow.starts_with(" ≡"), "{narrow}");
    assert!(!narrow.contains("▾ Gallery"), "{narrow}");
    press(&mut view, Key::F(9));
    let shown = view.screen_text(100, 40);
    assert!(shown.contains("▾ Gallery"), "{shown}");
    press(&mut view, Key::Down);
    press(&mut view, Key::Down);
    press(&mut view, Key::Enter);
    assert_eq!(view.session().path(), GALLERY_DETAIL_PATH);
}

#[test]
fn the_drop_down_list_opens_under_its_field() {
    let mut view = list_view();
    press(&mut view, Key::F(4));
    let text = view.screen_text(100, 40);
    assert!(text.contains("Screen Theme Type"), "{text}");
    assert!(text.contains("(none)"), "{text}");
    press(&mut view, Key::Down);
    press(&mut view, Key::Enter);
    let picked = view.screen_text(100, 40);
    assert!(picked.contains("[Screen Theme Type"), "{picked}");
}

#[test]
fn the_leave_confirmation_and_the_help_show_over_the_screen() {
    let mut view = list_view();
    press(&mut view, Key::Tab);
    press(&mut view, Key::Char('z'));
    view.on_key(&KeyPress::with_ctrl(Key::Char('q')));
    let ask = view.screen_text(100, 40);
    assert!(ask.contains("Leave without saving"), "{ask}");
    assert!(ask.contains("[ Stay ]"), "{ask}");
    press(&mut view, Key::Escape);
    // F1 lists the keymap the theme left: here back is on F2.
    let link = view.link().clone();
    link.answer_shell(ShellInfo {
        keys: BTreeMap::from([("back".to_string(), "f2".to_string())]),
        ..ShellInfo::default()
    });
    let mut themed = AppView::with_session(Session::start(GALLERY_LIST_PATH), link);
    themed.set_clock("Tue 14:32");
    themed.run_requests();
    press(&mut themed, Key::F(1));
    let help = themed.screen_text(100, 40);
    assert!(help.contains("Back             F2"), "{help}");
    assert!(!help.contains("F3"), "{help}");
    press(&mut themed, Key::Escape);
    let line = themed.screen_text(100, 40);
    assert!(line.contains("F2=Back"), "{line}");
}

#[test]
fn control_characters_in_a_value_never_reach_the_terminal() {
    let json = "{\"v\":1,\"screen\":{\"path\":\"/x\",\"title\":\"X\"},\"c\":[{\"t\":\"text\",\"id\":\"t\",\"text\":\"a\\u001b]52;c;Zm9v\\u0007b\\u202Ec\"}]}";
    let link = FakeLink::from_json(&[json]).unwrap();
    let mut view = view_of(ScreenModel::from_json(json).unwrap(), link);
    let text = view.screen_text(80, 20);
    assert!(text.contains("a]52;c;Zm9vbc"), "{text}");
    assert!(!text.contains('\u{1b}') && !text.contains('\u{202e}'), "{text}");
}

/// Text with a terminal's controls: an OSC 52 clipboard write ended by BEL, a C1 CSI, a right-to-left override and an
/// isolate. [`HOSTILE_DRAWN`] is what is left of it to draw.
const HOSTILE: &str = "a\u{1b}]52;c;Zm9v\u{7}b\u{9b}31mc\u{202e}d\u{2067}e";
const HOSTILE_DRAWN: &str = "a]52;c;Zm9vb31mcde";

/// No control character (other than the newline between lines) and no bidirectional override or isolate.
fn drawable(text: &str) -> bool {
    !text.chars().any(|ch| {
        (ch.is_control() && ch != '\n')
            || ('\u{202a}'..='\u{202e}').contains(&ch)
            || ('\u{2066}'..='\u{2069}').contains(&ch)
    })
}

/// SEC-CLI-93: text that does not come in the screen model, which is cleaned when it is read, is cleaned where it
/// becomes a cell: a menu title from the shell's data and a transition's message reach no cell, no snapshot
/// (`moqui tui --snapshot`) and no agent answer with a control character or a bidirectional override.
#[test]
fn control_characters_from_outside_the_screen_model_never_reach_the_terminal() {
    let json = r#"{"v":1,"screen":{"path":"/c","title":"C"},"c":[{"t":"form","id":"C","name":"C","transitionUrl":"/c/save",
        "c":[{"t":"field","id":"C.go","name":"go","title":"Go","w":{"kind":"submit","text":"Go"}}]}]}"#;
    let link = FakeLink::from_json(&[json]).unwrap();
    link.answer_shell(ShellInfo {
        menu: vec![MenuItem {
            title: HOSTILE.to_string(),
            url: "/c".to_string(),
            children: Vec::new(),
            disabled: false,
            group: String::new(),
        }],
        ..ShellInfo::default()
    });
    link.answer_transition("/c/save", TransitionOutcome::saved(HOSTILE));
    // The snapshot: at 180 columns the drawer docks, with the menu's title.
    let snapshot = moqui_tui::snapshot(link.clone(), "/c", 180, 40, Theme::built_in(true));
    assert!(snapshot.contains(HOSTILE_DRAWN), "{snapshot}");
    assert!(drawable(&snapshot), "{snapshot:?}");
    // The cells the terminal's writer gets, after the transition put its message on the message line.
    let mut view = AppView::with_session(Session::start("/c"), link.clone());
    view.set_clock("Tue 14:32");
    view.session_mut().resize(180, 40);
    view.run_requests();
    while view.session().focus_id() != "C.go" {
        press(&mut view, Key::Tab);
    }
    press(&mut view, Key::Enter);
    view.run_requests();
    assert_eq!(view.session().message(), HOSTILE_DRAWN);
    let mut buffer = Buffer::new(180, 40);
    view.render(&mut RenderContext::new(&mut buffer, Rect::new(0, 0, 180, 40)));
    let cells: String = (0..40)
        .flat_map(|y| (0..180).map(move |x| (x, y)))
        .filter_map(|(x, y)| buffer.get(x, y))
        .filter(|cell| !cell.is_continuation())
        .map(|cell| cell.symbol)
        .collect();
    assert_eq!(
        cells.matches(HOSTILE_DRAWN).count(),
        2,
        "the menu title and the message: {cells}"
    );
    assert!(drawable(&cells), "{cells:?}");
    // The agent's answers, as text and as JSON: the message line and the screen's rows.
    let mut agent = Agent::open(link, "/c", 180, 40);
    let answer = agent.run("do Go");
    assert!(
        answer.text.contains(&format!("message {HOSTILE_DRAWN}")),
        "{}",
        answer.text
    );
    assert_eq!(answer.text.matches(HOSTILE_DRAWN).count(), 3, "{}", answer.text);
    assert!(drawable(&answer.text), "{:?}", answer.text);
    agent.set_json(true);
    let answer = agent.run("look");
    assert!(answer.text.contains(HOSTILE_DRAWN), "{}", answer.text);
    assert!(
        drawable(&answer.text) && !answer.text.contains("\\u001b"),
        "{}",
        answer.text
    );
}

/// The login dialog in setup, on a server with no accounts: its five fields (the passwords masked), the rule hint and
/// the keys.
#[test]
fn the_setup_dialog_is_drawn_with_its_fields_and_rules() {
    let link = gallery_link();
    link.require_login("pw");
    link.need_initial_admin(AdminSetup {
        min_length: 12,
        min_digits: 1,
        min_others: 1,
        secret_required: false,
    });
    let mut session = Session::start(GALLERY_LIST_PATH);
    session.set_login_name(Some("admin".to_string()));
    session.run_now(&link);
    session.set_login_field(1, "Secret-pass-1");
    session.set_login_field(2, "Secret-pass-1");
    session.set_login_field(3, "Ada Admin");
    session.set_login_field(4, "ada@example.com");
    let mut view = AppView::with_session(session, link);
    view.set_clock("Tue 14:32");
    let text = view.screen_text(100, 40);
    assert!(text.contains("Welcome to your new system"), "{text}");
    assert!(text.contains("at least 12 characters, 1 digit, 1 other"), "{text}");
    assert!(text.contains("Ada Admin") && !text.contains("Secret-pass-1"), "{text}");
    assert!(text.contains("Also join ADMIN_ADV") && text.contains(": [ ]"), "{text}");
    golden("login-setup-100x40", &text);
}

fn golden(name: &str, actual: &str) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/snapshots")
        .join(format!("{name}.txt"));
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().expect("snapshots dir")).unwrap();
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("read {}: {err}. Set UPDATE_GOLDEN=1", path.display()));
    assert_eq!(expected, actual, "{}", path.display());
}

const PHASE3_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/p3", "title": "Phase 3" },
  "c": [
    { "t": "statusBar", "id": "Status", "text": "Approved",
      "stages": [ { "statusId": "P", "label": "Placed", "state": "done" }, { "statusId": "A", "label": "Approved", "state": "current" },
                  { "statusId": "S", "label": "Shipped", "state": "todo" } ],
      "c": [ { "t": "link", "id": "Status.S", "text": "Ship", "url": "/p3/setStatus?statusId=S", "method": "post",
               "kind": "hidden-form-link", "btnType": "primary" } ] },
    { "t": "buttonMenu", "id": "More", "text": "More",
      "c": [ { "t": "link", "id": "m1", "text": "Print", "url": "/print" }, { "t": "link", "id": "m2", "text": "Copy", "url": "/copy" } ] },
    { "t": "box", "id": "Tree", "title": "Accounts",
      "c": [ { "t": "tree", "id": "Accounts", "url": "/p3/actions/Accounts" } ] },
    { "t": "box", "id": "Extra", "title": "More options", "initial": "closed",
      "c": [ { "t": "text", "id": "x", "text": "hidden until opened" } ] },
    { "t": "formList", "id": "Items", "name": "Items", "transitionUrl": "/p3/update",
      "columns": [{ "title": "Item" }, { "title": "Qty / Unit" }],
      "rows": [
        { "id": "I1", "cells": [ "Widget", [ { "t": "field", "id": "Items.qty.I1", "name": "qty", "title": "", "w": { "kind": "textLine", "value": "4" } }, "each" ] ],
          "hidden": [{ "name": "itemId", "value": "I1" }] },
        { "id": "I2", "cells": [ "Bracket", [ { "t": "field", "id": "Items.qty.I2", "name": "qty", "title": "", "w": { "kind": "textLine", "value": "12" } }, "box" ] ],
          "hidden": [{ "name": "itemId", "value": "I2" }] }
      ] },
    { "t": "component", "id": "Pipeline", "name": "board", "base": "/p3",
      "props": { "source": "boardRows", "groups": "stages", "groupOf": "stage", "fields": ["amount"] } },
    { "t": "html", "id": "Doc", "blocks": [ { "kind": "p", "text": "See the guide[1]." } ],
      "links": [ { "text": "the guide", "url": "https://docs.example/guide" } ] }
  ]
}"#;

fn phase3_view() -> AppView {
    let link = FakeLink::from_json(&[PHASE3_JSON]).unwrap();
    link.answer_json(
        "/p3/actions/Accounts",
        BTreeMap::new(),
        serde_json::json!([
            { "id": "1000", "text": "Assets", "children": [ { "id": "1100", "text": "Cash", "children": false } ] },
            { "id": "2000", "text": "Liabilities", "children": true }
        ]),
    );
    link.answer_json(
        "/p3/boardRows",
        BTreeMap::new(),
        serde_json::json!({ "stages": [{ "id": "q", "name": "Qualify", "color": "grey-6" }, { "id": "w", "name": "Won", "color": "positive" }],
            "rows": [ { "id": "O1", "title": "Acme expansion", "amount": 120000, "stage": "q" },
                      { "id": "O2", "title": "Beta pilot", "amount": 45000, "stage": "w" } ] }),
    );
    link.answer_json(
        "/shellSearch",
        BTreeMap::new(),
        serde_json::json!({ "groups": [{ "label": "Orders", "rows": [{ "title": "SO-10023", "subtitle": "Acme", "url": "/o?id=SO-10023" }] }] }),
    );
    link.answer_shell(ShellInfo {
        apps: vec![MenuItem {
            title: "Sales".to_string(),
            url: "/apps/sales".to_string(),
            children: Vec::new(),
            disabled: false,
            group: String::new(),
        }],
        counts: BTreeMap::from([
            ("chat".to_string(), 1),
            ("notifications".to_string(), 2),
            ("today".to_string(), 3),
        ]),
        ..ShellInfo::default()
    });
    let mut view = AppView::with_session(Session::start("/p3"), link);
    view.set_clock("Tue 14:32");
    view.session_mut().resize(100, 40);
    view.run_requests();
    view
}

/// The `code` component: the gutter with its problem marks, the highlighted text (drawn as plain text here), the cursor
/// and the status line with the problem under the cursor.
#[test]
fn code_editor_snapshot() {
    let json = r#"{"v":1,"screen":{"path":"/code","title":"Code"},"c":[{"t":"component","id":"Editor","name":"code","base":"/code",
        "props":{"language":"xml","cursorLine":3,"rows":8,
        "text":"<screen require-authentication=\"false\">\n    <!-- the list -->\n    <widgets>\n        <label text=\"${name}\" typo=\"x\"/>\n    </widgets>\n</screen>",
        "problems":[{"line":4,"column":40,"severity":"error","message":"typo is not an attribute of label"},
            {"line":3,"column":5,"severity":"warning","message":"widgets is empty"}]}}]}"#;
    let link = FakeLink::from_json(&[json]).unwrap();
    let mut view = view_of(ScreenModel::from_json(json).unwrap(), link);
    view.session_mut().resize(100, 40);
    while view.session().focus_id() != "Editor" {
        press(&mut view, Key::Tab);
    }
    press(&mut view, Key::Down);
    press(&mut view, Key::End);
    golden("code-100x40", &view.screen_text(100, 40));
}

#[test]
fn phase_three_pieces_and_overlays() {
    let mut view = phase3_view();
    golden("structure-100x40", &view.screen_text(100, 40));
    view.session_mut().resize(180, 50);
    golden("structure-180x50", &view.screen_text(180, 50));
    view.session_mut().resize(100, 40);
    // F10 on the list: the row editor, then the actions menu.
    while view.session().focus_id() != "Items" {
        press(&mut view, Key::Tab);
    }
    press(&mut view, Key::Char('e'));
    golden("row-editor-100x40", &view.screen_text(100, 40));
    press(&mut view, Key::Escape);
    press(&mut view, Key::F(10));
    golden("actions-100x40", &view.screen_text(100, 40));
    press(&mut view, Key::Escape);
    view.on_key(&KeyPress::with_ctrl(Key::Char('k')));
    for ch in "sa".chars() {
        press(&mut view, Key::Char(ch));
    }
    view.session_mut()
        .on_time(std::time::Instant::now() + std::time::Duration::from_secs(1));
    view.run_requests();
    golden("palette-100x40", &view.screen_text(100, 40));
}

/// A text area longer than its rows scrolls: the cursor at the end shows the last lines with `▲` on the bar, PgUp shows
/// the lines before with `▼` below them, and a Markdown preview scrolls the same way.
#[test]
fn a_long_text_area_scrolls_with_its_cursor() {
    let body: Vec<String> = (1..=30).map(|n| format!("- line {n:02}")).collect();
    let json = format!(
        r#"{{ "v": 1, "screen": {{ "path": "/note", "title": "Note" }}, "c": [
        {{ "t": "form", "id": "Note", "name": "Note", "transitionUrl": "/note/save", "c": [
          {{ "t": "field", "id": "Note.body", "name": "body", "title": "Body",
            "w": {{ "kind": "textArea", "value": {}, "rows": 5, "editorType": "md" }} }},
          {{ "t": "field", "id": "Note.html", "name": "html", "title": "HTML body",
            "w": {{ "kind": "textArea", "value": "<p>Keep this HTML</p>", "editorType": "html", "readOnly": true }} }}
        ] }} ] }}"#,
        serde_json::to_string(&body.join("\n")).unwrap()
    );
    let link = FakeLink::from_json(&[json.as_str()]).unwrap();
    let model = link.level("/note", &BTreeMap::new()).unwrap();
    let mut view = view_of(model, link);
    assert!(view.session_mut().focus_key("Note.body"));
    // The cursor starts at the end of the text, so its last lines show.
    let text = view.screen_text(100, 30);
    assert!(
        text.contains("line 30") && text.contains("line 26") && !text.contains("line 25"),
        "{text}"
    );
    assert!(text.contains("▲"), "{text}");
    assert!(text.contains("<p>Keep this HTML</p>"), "{text}");
    assert!(
        text.contains("HTML is read-only in the terminal. Use the browser form."),
        "{text}"
    );
    assert_eq!(text.matches("HTML is read-only").count(), 1, "{text}");
    assert!(
        !view.session_mut().focus_key("Note.html"),
        "read-only HTML has no edit target"
    );
    assert_eq!(view.session().buffer("Note.html"), "<p>Keep this HTML</p>");
    press(&mut view, Key::PageUp);
    let text = view.screen_text(100, 30);
    assert!(text.contains("line 21") && !text.contains("line 26"), "{text}");
    assert!(text.contains("▼"), "{text}");
    for _ in 0..40 {
        press(&mut view, Key::Up);
    }
    let text = view.screen_text(100, 30);
    assert!(text.contains("line 01") && !text.contains("line 06"), "{text}");
    // The preview scrolls by PgDn.
    press(&mut view, Key::F(4));
    let text = view.screen_text(100, 30);
    assert!(text.contains("F4=Source") && !text.contains("line 06"), "{text}");
    press(&mut view, Key::PageDown);
    let text = view.screen_text(100, 30);
    assert!(text.contains("line 06") && text.contains("▲"), "{text}");
    let narrow = view.screen_text(40, 30);
    let words = narrow.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        words.contains("HTML is read-only in the terminal. Use the browser form."),
        "{narrow}"
    );
    assert_eq!(view.session().buffer("Note.html"), "<p>Keep this HTML</p>");
}

#[test]
fn radio_labels_wrap_without_covering_the_next_field_or_changing_keyboard_selection() {
    let json = r#"{ "v": 1, "screen": { "path": "/radio", "title": "Radio labels" }, "c": [
      { "t": "form", "id": "R", "name": "R", "c": [
        { "t": "field", "id": "R.audience", "name": "audience", "title": "Reply to",
          "w": { "kind": "radio", "value": "everyone", "options": [
            { "value": "everyone", "label": "Everyone who writes" },
            { "value": "contacts", "label": "My contacts and people inside the organization" },
            { "value": "internal", "label": "Only people inside the organization" }
          ] } },
        { "t": "field", "id": "R.after", "name": "after", "title": "Next field",
          "w": { "kind": "textLine", "value": "AFTER_RADIO" } },
        { "t": "field", "id": "R.days", "name": "days", "title": "Days",
          "w": { "kind": "check", "value": "[\"1\"]", "options": [
            { "value": "1", "label": "Monday" }, { "value": "7", "label": "Sunday" } ] } }
      ] }
    ] }"#;
    let mut beside: serde_json::Value = serde_json::from_str(json).unwrap();
    let fields = beside["c"][0]["c"].as_array_mut().unwrap();
    let audience = fields.remove(0);
    fields.insert(
        0,
        serde_json::json!({ "t": "row", "id": "R.row", "c": [
        audience,
        { "t": "field", "id": "R.neighbor", "name": "neighbor", "title": "Beside radio",
          "w": { "kind": "textLine", "value": "ADJACENT_CELL" } }
    ] }),
    );
    let beside = beside.to_string();
    for (width, alongside) in [(40, false), (100, false), (220, false), (220, true)] {
        let fixture = if alongside { beside.as_str() } else { json };
        let model = ScreenModel::from_json(fixture).unwrap();
        let mut view = view_of(model, FakeLink::from_json(&[fixture]).unwrap());
        assert!(view.session_mut().focus_key("R.audience"));
        let text = view.screen_text(width, 30);
        let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(words.contains("[x] Monday") && words.contains("[ ] Sunday"), "{text}");
        for label in [
            "Everyone who writes",
            "My contacts and people inside the organization",
            "Only people inside the organization",
        ] {
            assert!(words.contains(label), "{width}: {text}");
        }
        assert_eq!(text.matches("(•)").count(), 1, "{text}");
        let rows: Vec<&str> = text.lines().collect();
        let first = rows
            .iter()
            .position(|line| line.contains("Everyone who writes"))
            .unwrap();
        let last = rows.iter().rposition(|line| line.contains("organization")).unwrap();
        let after = rows.iter().position(|line| line.contains("AFTER_RADIO")).unwrap();
        assert!(after > last, "wrapped rows must be reserved: {text}");
        assert_eq!(
            first == last,
            width == 220 && !alongside,
            "inline when the full group fits: {text}"
        );
        if alongside {
            let neighbor = rows.iter().position(|line| line.contains("ADJACENT_CELL")).unwrap();
            assert_eq!(neighbor, first, "the adjacent field remains on the same row: {text}");
        }
        assert_eq!(
            view.session()
                .focus_order()
                .iter()
                .filter(|item| item.key == "R.audience")
                .count(),
            1
        );
        if width == 40 {
            press(&mut view, Key::Right);
            assert_eq!(view.session().buffer("R.audience"), "contacts");
            assert_eq!(view.session().focus_id(), "R.audience");
            let selected = view.screen_text(width, 30);
            assert!(selected.contains("(•) My contacts"), "{selected}");
            assert_eq!(selected.matches("(•)").count(), 1, "{selected}");
            press(&mut view, Key::Left);
            assert_eq!(view.session().buffer("R.audience"), "everyone");
            press(&mut view, Key::Tab);
            assert_eq!(view.session().focus_id(), "R.after");
        }
        if width == 100 {
            assert!(view.session_mut().focus_key("R.days"));
            press(&mut view, Key::Char(' '));
            let picker = view.screen_text(width, 30);
            assert_eq!(picker.matches("[x] Monday").count(), 2, "{picker}");
            assert!(picker.contains("Space=Toggle  Enter=Done"), "{picker}");
        }
    }
}

/// A row of tabs wider than the terminal goes on to a second line, so no tab is cut off (Dev AIDE's entity editor at 80
/// columns lost Seed data, Doc and Text).
#[test]
fn tabs_that_do_not_fit_wrap_onto_another_line() {
    let items: Vec<String> = [
        "Fields 11",
        "Relationships 3",
        "Indexes",
        "Incoming",
        "EECA rules 0",
        "Table",
        "Seed data",
        "Doc",
        "Text",
    ]
    .iter()
    .enumerate()
    .map(|(at, title)| format!(r#"{{"title":"{title}","url":"/t?tab={at}","active":{}}}"#, at == 0))
    .collect();
    let json = format!(
        r#"{{"v":1,"screen":{{"path":"/t","title":"T"}},"c":[{{"t":"subscreens","id":"Tabs","kind":"tab","items":[{}],"c":[{{"t":"text","id":"body","text":"Body"}}]}}]}}"#,
        items.join(",")
    );
    let model = ScreenModel::from_json(&json).unwrap();
    let link = FakeLink::from_json(&[json.as_str()]).unwrap();
    let text = render_text(&model, &link, 80, 12);
    assert!(text.contains("9:Text"), "{text}");
    let tabs: Vec<&str> = text
        .lines()
        .filter(|line| line.contains(":Fields") || line.contains("9:Text"))
        .collect();
    assert_eq!(tabs.len(), 2, "{text}");
    assert!(text.contains("Body"), "{text}");
}

/// A button menu opens under its button, not in the middle of the screen.
#[test]
fn a_button_menu_opens_under_its_button() {
    let json = r#"{"v":1,"screen":{"path":"/m","title":"M"},"c":[
        {"t":"buttonMenu","id":"FileMenu","text":"File","c":[
            {"t":"link","id":"m1","text":"Rename the file","url":"/m/rename"},
            {"t":"link","id":"m2","text":"Delete the file","url":"/m/delete"}]}]}"#;
    let link = FakeLink::from_json(&[json]).unwrap();
    let mut view = view_of(ScreenModel::from_json(json).unwrap(), link);
    for _ in 0..5 {
        if view.session().focus_id() == "FileMenu" {
            break;
        }
        press(&mut view, Key::Tab);
    }
    press(&mut view, Key::Enter);
    let text = view.screen_text(160, 50);
    let lines: Vec<&str> = text.lines().collect();
    let button = lines.iter().position(|line| line.contains("File ▾")).expect(&text);
    let title = lines
        .iter()
        .position(|line| line.contains(" File ") && line.contains('┌'))
        .expect(&text);
    assert_eq!(title, button + 1, "{text}");
}

/// A long display value in a row of fields wraps in its own cell: it ran to the screen's edge, over the next field's
/// label (ACC-UI-007, Accounting setup's Chart beside its Base currency).
#[test]
fn a_long_display_value_in_a_field_row_wraps_in_its_cell() {
    let json = r#"{"v":1,"screen":{"path":"/b","title":"B"},"c":[
        {"t":"form","id":"F","name":"F","c":[{"t":"row","id":"F.r","c":[
            {"t":"field","id":"F.chart","name":"chart","title":"Chart","w":{"kind":"display","text":"The standard chart of accounts with every account a small company needs and the accounts its reports read"}},
            {"t":"field","id":"F.currency","name":"currency","title":"Base currency","w":{"kind":"display","text":"USD"}}]}]}]}"#;
    let model = ScreenModel::from_json(json).unwrap();
    let link = FakeLink::from_json(&[json]).unwrap();
    let text = render_text(&model, &link, 120, 16);
    let label = text
        .lines()
        .find(|line| line.contains("Base currency"))
        .unwrap_or_default();
    // the label is whole and nothing of the chart's text runs past the start of its cell
    let at = label.find("Base currency").unwrap();
    assert!(
        !label[at..].contains("accounts") && !label[at..].contains("company"),
        "{text}"
    );
    assert!(text.contains("USD"), "{text}");
    assert!(text.contains("reports read"), "{text}");
}

/// A list as the TUI review found it (2026-11-15): a skip-header list draws no titles; the show-total row is bold with
/// no checkbox and is not counted; a cell's row actions share a line; a long value column is shortened to the room
/// left; and a row takes only the lines of the columns drawn.
#[test]
fn list_headers_totals_actions_and_columns_as_drawn() {
    let long = "A value long enough that it does not fit the room left beside the other columns of this list";
    let json = format!(
        r#"{{"v":1,"screen":{{"path":"/l","title":"L"}},"c":[
        {{"t":"formList","id":"Bare","name":"Bare","skipHeader":true,"columns":[{{"title":"Name Text"}}],
          "rows":[{{"id":"1","cells":["Alpha"]}}]}},
        {{"t":"formList","id":"Sums","name":"Sums","rowSelection":{{"idField":"id"}},
          "columns":[{{"title":"Item"}},{{"title":"Act"}},{{"title":"Amount","align":"right"}}],
          "rows":[{{"id":"I1","cells":["Widget",[{{"t":"link","id":"o1","text":"Open","url":"/d","icon":"eye"}},
                     {{"t":"link","id":"c1","text":"Clone","url":"/c","method":"post"}}],"2"]}},
                  {{"id":"T","total":true,"cells":["","","2"]}}]}},
        {{"t":"formList","id":"Wide","name":"Wide","columns":[{{"title":"Key"}},{{"title":"Value","printWidth":"120"}},{{"title":"Stack"}}],
          "rows":[{{"id":"1","cells":["K1","{long}",["one","two","three"]]}}]}}
    ]}}"#
    );
    let model = ScreenModel::from_json(&json).unwrap();
    let link = FakeLink::from_json(&[&json]).unwrap();
    let mut view = view_of(model, link);
    let text = view.screen_text(80, 30);
    assert!(!text.contains("Name Text"), "{text}");
    assert!(text.contains("Alpha"), "{text}");
    // the actions side by side, the total row without a checkbox, one record counted
    assert!(text.contains("Open Clone"), "{text}");
    let total = text
        .lines()
        .find(|line| line.trim_end().ends_with(" 2") && !line.contains("Widget"))
        .unwrap_or_default();
    assert!(!total.contains("[ ]"), "{text}");
    assert!(text.contains("Rows 1–1 of 1"), "{text}");
    // the Value column is drawn, cut to the room left, and the Stack column behind ▸ adds no lines to the row
    let row = text.lines().find(|line| line.contains("K1")).unwrap_or_default();
    assert!(row.contains("A value long"), "{text}");
    assert!(!text.contains("two"), "{text}");
    let below = text
        .lines()
        .skip_while(|line| !line.contains("K1"))
        .nth(1)
        .unwrap_or_default();
    assert!(below.contains("Rows 1–1 of 1"), "{text}");
}

/// A field with no title (a lone editable) draws its value with no label and no colon.
#[test]
fn a_field_with_no_title_has_no_colon() {
    let json = r#"{"v":1,"screen":{"path":"/e","title":"E"},"c":[
        {"t":"field","id":"ed","name":"editable","title":"","w":{"kind":"display","text":"In progress"}}]}"#;
    let model = ScreenModel::from_json(json).unwrap();
    let link = FakeLink::from_json(&[json]).unwrap();
    let text = render_text(&model, &link, 100, 12);
    let line = text
        .lines()
        .find(|line| line.contains("In progress"))
        .unwrap_or_default();
    assert!(!line.contains(':'), "{text}");
}

/// Tabs past the ninth have no number, as only Alt+1 to Alt+9 open a tab.
#[test]
fn only_the_first_nine_tabs_are_numbered() {
    let items: Vec<String> = (1..=11)
        .map(|n| format!(r#"{{"title":"Tab{n}","url":"/t/T{n}","active":{}}}"#, n == 1))
        .collect();
    let json = format!(
        r#"{{"v":1,"screen":{{"path":"/t","title":"T"}},"c":[{{"t":"subscreens","id":"s","kind":"tab","items":[{}],"c":[]}}]}}"#,
        items.join(",")
    );
    let model = ScreenModel::from_json(&json).unwrap();
    let link = FakeLink::from_json(&[&json]).unwrap();
    let text = render_text(&model, &link, 200, 12);
    assert!(text.contains("9:Tab9"), "{text}");
    assert!(text.contains("Tab10") && !text.contains("10:Tab10"), "{text}");
}

/// A form field whose widget is a link draws its title as the label, with the link where a value goes, and Enter on
/// it follows the link.
#[test]
fn a_fields_link_is_drawn_after_its_label() {
    let json = r#"{"v":1,"screen":{"path":"/request","title":"Request"},"c":[{"t":"form","id":"Facts","name":"Facts","c":[
        {"t":"link","id":"Facts.target","text":"Lathe 3","url":"/asset","kind":"anchor","label":"Equipment or facility"},
        {"t":"field","id":"Facts.by","name":"by","title":"Reported by","w":{"kind":"display","text":"Joe"}}]}]}"#;
    let asset = r#"{"v":1,"screen":{"path":"/asset","title":"Asset"},"c":[]}"#;
    let link = FakeLink::from_json(&[json, asset]).unwrap();
    let mut view = view_of(ScreenModel::from_json(json).unwrap(), link);
    let text = view.screen_text(100, 30);
    let line = text
        .lines()
        .find(|line| line.contains("Lathe 3"))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(line.contains("Equipment or fa") && line.contains(": "), "{text}");
    assert!(
        text.lines()
            .any(|line| line.contains("Reported by") && line.contains("Joe")),
        "{text}"
    );
    for _ in 0..5 {
        if view.session().focus_id() == "Facts.target" {
            break;
        }
        press(&mut view, Key::Tab);
    }
    assert_eq!(view.session().focus_id(), "Facts.target", "{text}");
    press(&mut view, Key::Enter);
    assert_eq!(view.session().path(), "/asset");
}

/// A list's find footer names a drop-down's, radio's or check's value by its option's label, not its id.
#[test]
fn the_find_footer_shows_option_labels() {
    let model = ScreenModel::from_json(
        r#"{"v":1,"screen":{"path":"/approvals","title":"Approvals"},"c":[
          {"t":"formList","id":"Items","name":"Items","columns":[{"title":"Name"}],
           "rows":[{"id":"1","cells":["Anvil"]}],
           "headerFields":[
             {"t":"field","id":"Items.list","name":"list","title":"List","w":{"kind":"radio","value":"toApprove",
               "options":[{"value":"toApprove","label":"To approve"},{"value":"mine","label":"Mine"}]}},
             {"t":"field","id":"Items.statusId","name":"statusId","title":"Status","w":{"kind":"dropDown","value":"ST_A,ST_B",
               "options":[{"value":"ST_A","label":"Approved"},{"value":"ST_B","label":"Billed"}]}},
             {"t":"field","id":"Items.name","name":"name","title":"Name","w":{"kind":"textLine","value":"anv"}}]}]}"#,
    )
    .unwrap();
    let text = render_text(&model, &FakeLink::from_json(&[]).unwrap(), 160, 20);
    assert!(
        text.contains("Find: List = To approve, Status = Approved, Billed, Name = anv"),
        "{text}"
    );
    assert!(!text.contains("toApprove") && !text.contains("ST_A"), "{text}");
}

/// Link buttons drawn as tabs (Product 360's) mark the current one only by `btn-type="primary"`: a button with no type
/// is a plain one, the primary one is bold, so it stands out without color; a view chooser marked only by a check icon
/// (Cases' views) shows the check.
#[test]
fn a_primary_link_button_stands_out_and_a_check_icon_is_drawn() {
    let model = ScreenModel::from_json(
        r#"{"v":1,"screen":{"path":"/p/Summary","title":"Summary"},"c":[
          {"t":"link","id":"tabSummary","text":"Summary","url":"/p/Summary","kind":"anchor-button","btnType":"primary"},
          {"t":"link","id":"tabPrices","text":"Prices","url":"/p/Prices","kind":"anchor-button"},
          {"t":"link","id":"viewMine","text":"Assigned to me","url":"/p/Summary?view=mine","kind":"anchor-button","icon":"sym_o_check"},
          {"t":"link","id":"viewAll","text":"All permitted","url":"/p/Summary?view=all","kind":"anchor-button"}]}"#,
    )
    .unwrap();
    let view = view_of(model, FakeLink::from_json(&[]).unwrap());
    let mut buffer = Buffer::new(120, 20);
    view.render(&mut RenderContext::new(&mut buffer, Rect::new(0, 0, 120, 20)));
    let find = |text: &str| {
        (0..20u16).find_map(|y| {
            let line: String = (0..120).map(|x| buffer.get(x, y).unwrap().symbol).collect();
            line.find(text).map(|at| (line[..at].chars().count() as u16, y))
        })
    };
    let (x, y) = find("Summary ]").expect("the Summary button");
    let (px, py) = find("Prices ]").expect("the Prices button");
    // the current tab focus may sit on the first button, so its look is read off a letter beyond the focus mark
    assert!(buffer.get(x + 2, y).unwrap().modifier.contains(Modifier::BOLD));
    assert!(!buffer.get(px + 2, py).unwrap().modifier.contains(Modifier::BOLD));
    assert_ne!(buffer.get(x + 2, y).unwrap().fg, buffer.get(px + 2, py).unwrap().fg);
    assert!(find("✓ Assigned to me").is_some());
    assert!(find("✓ All permitted").is_none());
}

/// A text's tone (a status-chip's color, Big-Reviews1 5.1) is drawn in the theme's role of that color: a strong one bold,
/// a grey one muted, a color the theme has no role for in the text's color; in a list cell too, where it is not bold.
#[test]
fn a_toned_text_is_drawn_in_its_color() {
    let model = ScreenModel::from_json(
        r#"{"v":1,"screen":{"path":"/chips","title":"Chips"},"c":[
          {"t":"text","id":"done","text":"Shipped","style":"strong","tone":"positive"},
          {"t":"text","id":"gone","text":"Withdrawn","tone":"grey-7"},
          {"t":"text","id":"odd","text":"Teal one","tone":"teal"},
          {"t":"formList","id":"Orders","name":"Orders","columns":[{"title":"Order"},{"title":"Status"}],
            "rows":[{"id":"O1","cells":["O1",{"t":"text","text":"Approved","style":"strong","tone":"primary"}]},
                    {"id":"O2","cells":["O2",{"t":"text","text":"Rejected","style":"strong","tone":"negative"}]}]}]}"#,
    )
    .unwrap();
    let theme = Theme::built_in(true);
    let color = |role: Role| theme.color(role).map(|rgb| Color::rgb(rgb.0, rgb.1, rgb.2));
    let mut view = view_of(model, FakeLink::from_json(&[]).unwrap());
    view.set_theme(theme.clone());
    let mut buffer = Buffer::new(100, 30);
    view.render(&mut RenderContext::new(&mut buffer, Rect::new(0, 0, 100, 30)));
    let cell = |text: &str| {
        let (x, y) = (0..30u16)
            .find_map(|y| {
                let line: String = (0..100).map(|x| buffer.get(x, y).unwrap().symbol).collect();
                line.find(text).map(|at| (line[..at].chars().count() as u16, y))
            })
            .unwrap_or_else(|| panic!("{text} is drawn"));
        *buffer.get(x + 1, y).unwrap()
    };
    assert_eq!(cell("Shipped").fg, color(Role::Positive));
    assert!(cell("Shipped").modifier.contains(Modifier::BOLD));
    assert_eq!(cell("Withdrawn").fg, color(Role::Muted));
    assert_eq!(cell("Teal one").fg, color(Role::Text));
    assert_eq!(cell("Rejected").fg, color(Role::Negative));
    assert!(!cell("Rejected").modifier.contains(Modifier::BOLD));
}
