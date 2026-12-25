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

use super::*;

fn facts(origin: Origin) -> LineFacts {
    LineFacts {
        direct: true,
        node_member: true,
        members: 2,
        other_member: Some("EX_JOHN_DOE".to_string()),
        sender_user_id: Some("EX_JOHN_DOE".to_string()),
        sender_allowed: true,
        origin,
    }
}

fn bridged(verified: bool) -> Origin {
    Origin::Bridged {
        external_room_id: "follow:1".to_string(),
        chat_bridge_id: "B1".to_string(),
        verified,
        text_max: 0,
    }
}

#[test]
fn a_local_session_is_verified() {
    assert_eq!(
        verdict(&facts(Origin::Local)),
        Verdict::Take {
            user_id: "EX_JOHN_DOE".to_string()
        }
    );
}

#[test]
fn a_bridged_line_takes_its_adapters_word() {
    assert!(matches!(verdict(&facts(bridged(false))), Verdict::Refuse(_)));
    assert_eq!(
        verdict(&facts(bridged(true))),
        Verdict::Take {
            user_id: "EX_JOHN_DOE".to_string()
        }
    );
}

#[test]
fn a_room_of_more_than_two_gets_no_answer() {
    let mut group = facts(Origin::Local);
    group.members = 3;
    group.other_member = None;
    // not a refusal of every message: no answer, logged
    assert!(matches!(verdict(&group), Verdict::Quiet(_)));
}

#[test]
fn the_room_alone_opens_nothing() {
    // a direct room someone made with the node: commands only for a user allowed them
    let mut stranger = facts(Origin::Local);
    stranger.sender_allowed = false;
    assert!(matches!(verdict(&stranger), Verdict::Refuse(_)));
    // and only from the room's own member
    let mut other = facts(Origin::Local);
    other.other_member = Some("SOMEONE_ELSE".to_string());
    assert!(matches!(verdict(&other), Verdict::Quiet(_)));
}

#[test]
fn the_nodes_own_message_and_other_rooms_are_ignored() {
    let mut own = facts(Origin::Local);
    own.sender_user_id = Some(NODE_USER_ID.to_string());
    assert_eq!(verdict(&own), Verdict::Ignore);
    let mut elsewhere = facts(Origin::Local);
    elsewhere.node_member = false;
    assert_eq!(verdict(&elsewhere), Verdict::Ignore);
    let mut private = facts(Origin::Local);
    private.direct = false;
    assert_eq!(verdict(&private), Verdict::Ignore);
}

#[test]
fn an_external_actor_is_refused() {
    let mut outside = facts(bridged(true));
    outside.sender_user_id = None;
    assert!(matches!(verdict(&outside), Verdict::Refuse(_)));
}

#[test]
fn the_command_line_waits_for_an_admin_session_over_a_bridge() {
    assert!(admin_open(&Origin::Local));
    // a bridged line, verified or not, goes through the mesh admin gate (super::mesh_admin::gate), never this
    assert!(!admin_open(&bridged(true)));
}

#[test]
fn lines_are_read_as_commands() {
    assert_eq!(parse("  "), Line::Empty);
    assert_eq!(parse("more"), Line::More);
    assert_eq!(parse("MORE"), Line::More);
    assert_eq!(
        parse("Service org.moqui.Foo.get#Bar {\"a\": 1}"),
        Line::Command {
            verb: "service".to_string(),
            args: "org.moqui.Foo.get#Bar {\"a\": 1}".to_string()
        }
    );
    assert_eq!(parse("js 1 + 1\njs 2"), Line::MultiLine);
    assert_eq!(
        parse("assist find the open orders\nand count them"),
        Line::Assist("find the open orders\nand count them".to_string())
    );
    assert_eq!(
        parse("more please"),
        Line::Command {
            verb: "more".to_string(),
            args: "please".to_string()
        }
    );
}

fn registered(verb: &str, permission: &str) -> Registered {
    Registered {
        verb: verb.to_string(),
        service_name: format!("test.Commands.run#{verb}"),
        required_permission: permission.to_string(),
        description: String::new(),
        args_hint: String::new(),
        changing: false,
    }
}

#[test]
fn a_registered_command_comes_before_the_command_line() {
    let list = vec![
        registered("status", "CHAT_COMMAND"),
        registered("jobs", "ADMIN_OPERATION_VIEW"),
    ];
    let all = |_: &str| true;
    let commands_only = |permission: &str| permission == "CHAT_COMMAND";
    let none = |_: &str| false;
    assert_eq!(route("status", &list, &all), Route::Registered(&list[0]));
    assert_eq!(route("jobs", &list, &commands_only), Route::Refused);
    // without the registered status's permission, the prompt's status (its own gates decide)
    assert_eq!(route("status", &list, &none), Route::CommandLine);
    assert_eq!(route("js", &list, &none), Route::CommandLine);
    assert_eq!(route("sh", &list, &all), Route::NotOffered);
    assert_eq!(route("attach", &list, &all), Route::NotOffered);
    assert_eq!(route("frobnicate", &list, &all), Route::Unknown);
}

#[test]
fn a_short_answer_is_whole() {
    assert_eq!(
        cut("ok", 100, 2),
        Cut {
            shown: "ok".to_string(),
            rest: None
        }
    );
}

#[test]
fn a_long_answer_is_cut_at_a_line_with_a_note_and_the_rest() {
    let text = (1..=40).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
    let total = text.chars().count();
    let piece = cut(&text, 100, total);
    assert!(piece.shown.chars().count() <= 100, "{}", piece.shown);
    assert!(piece.shown.starts_with("line 1\nline 2"));
    let rest = piece.rest.expect("a rest");
    assert!(piece
        .shown
        .ends_with(&format!("(more: {} of {total} chars)", rest.chars().count())));
    // the cut is at a line end: the shown part ends a line and the rest starts the next one
    let last_shown = piece.shown.lines().rev().nth(1).expect("a line before the note");
    let next: usize = last_shown.trim_start_matches("line ").parse().expect("a line number");
    assert!(rest.starts_with(&format!("line {}", next + 1)), "{rest}");
    // and `more` cuts the rest again, with the whole answer's size
    let again = cut(&rest, 100, total);
    assert!(again.shown.contains(&format!("of {total} chars")));
}

#[test]
fn a_cut_keeps_whole_characters() {
    let text = "é".repeat(500);
    let piece = cut(&text, 60, 500);
    assert!(piece.shown.chars().count() <= 60);
    let rest = piece.rest.expect("a rest");
    let shown_chars = piece.shown.split('\n').next().expect("the text").chars().count();
    assert_eq!(shown_chars + rest.chars().count(), 500);
}

#[test]
fn a_bridges_limit_cuts_shorter_than_a_local_session() {
    assert_eq!(Origin::Local.text_max(), LOCAL_TEXT_MAX);
    let mesh = Origin::Bridged {
        external_room_id: "follow:1".to_string(),
        chat_bridge_id: "M".to_string(),
        verified: true,
        text_max: 133,
    };
    assert_eq!(mesh.text_max(), 133);
    assert_eq!(bridged(true).text_max(), LOCAL_TEXT_MAX);
}

#[test]
fn an_answer_is_escaped() {
    assert_eq!(html_of("<b>&", true), "<pre>&lt;b&gt;&amp;</pre>");
    assert_eq!(html_of("one\ntwo\n\nthree", false), "<p>one<br>two</p><p>three</p>");
}
