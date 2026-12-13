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

//! Ad-hoc commands and their forms against hand-written answers in the documented forms of XEP-0050 and XEP-0004
//! (JMP-Chat2 JC3 replaces them with the bot's own).

use minidom::Element;

use super::{commands_of, execute, list, Answer, Form, COMMANDS};
use crate::ns;

fn parse(xml: &str) -> Element {
    xml.parse().unwrap()
}

#[test]
fn the_commands_of_an_entity_are_its_disco_items() {
    let ask = list("l1", "+15550100002@moqui.local/moqui", "cheogram.com");
    assert_eq!(ask.attr("type"), Some("get"));
    assert_eq!(
        ask.get_child("query", ns::DISCO_ITEMS).unwrap().attr("node"),
        Some(COMMANDS)
    );
    let answer = parse(
        "<iq xmlns='jabber:client' type='result' id='l1'><query xmlns='http://jabber.org/protocol/disco#items' \
         node='http://jabber.org/protocol/commands'><item jid='cheogram.com' node='reset-sip-account' name='Reset SIP Account'/>\
         <item jid='cheogram.com' node='configure-calls'/></query></iq>",
    );
    let commands = commands_of(&answer);
    assert_eq!(commands.len(), 2);
    assert_eq!(commands[0].name, "Reset SIP Account");
    assert_eq!(
        commands[1].name, "configure-calls",
        "a command with no name is named by its node"
    );
}

#[test]
fn a_commands_form_is_read_whole_and_submitted_with_the_values_given() {
    let answer = Answer::of(&parse(
        "<iq xmlns='jabber:client' type='result' id='x1'><command xmlns='http://jabber.org/protocol/commands' \
         node='configure-calls' sessionid='s-1' status='executing'><actions execute='complete'><complete/></actions>\
         <x xmlns='jabber:x:data' type='form'><title>Configure Calls</title><instructions>Where calls go</instructions>\
         <field var='FORM_TYPE' type='hidden'><value>jabber:x:jmp-calls</value></field>\
         <field var='forward' type='list-single' label='Forward calls to'><required/>\
         <option label='This JID'><value>jid</value></option><option label='SIP'><value>sip</value></option>\
         <value>sip</value></field><field var='note' type='fixed'><value>Changes apply at once</value></field>\
         </x></command></iq>",
    ));
    assert_eq!(answer.session, "s-1");
    assert_eq!(answer.status, "executing");
    assert_eq!(answer.actions, ["complete"]);
    let form = answer.form.unwrap();
    assert_eq!(form.title, "Configure Calls");
    let forward = form.field("forward").unwrap();
    assert!(forward.required);
    assert_eq!(forward.kind, "list-single");
    assert_eq!(forward.options.len(), 2);
    assert_eq!(forward.value(), "sip");
    let submitted = form.submit(&[("forward".to_string(), vec!["jid".to_string()])]);
    let read = Form::parse(&submitted);
    assert_eq!(read.kind, "submit");
    assert_eq!(read.field("forward").unwrap().value(), "jid");
    assert_eq!(
        read.field("FORM_TYPE").unwrap().value(),
        "jabber:x:jmp-calls",
        "the hidden field kept"
    );
    assert!(read.field("note").is_none(), "a fixed field is not submitted");
    let run = execute(
        "x2",
        "a@b/c",
        "cheogram.com",
        "configure-calls",
        "complete",
        "s-1",
        Some(submitted),
    );
    let command = run.get_child("command", COMMANDS).unwrap();
    assert_eq!(command.attr("sessionid"), Some("s-1"));
    assert!(command.get_child("x", ns::DATA).is_some());
}

#[test]
fn a_completed_command_has_its_notes_and_a_refused_one_its_condition() {
    let done = Answer::of(&parse(
        "<iq xmlns='jabber:client' type='result' id='x3'><command xmlns='http://jabber.org/protocol/commands' \
         node='reset-sip-account' status='completed'><note type='info'>Your SIP account was reset</note>\
         <x xmlns='jabber:x:data' type='result'><field var='username' label='Username'><value>15550100002</value></field>\
         <field var='password' label='Password'><value>apple banana cherry</value></field>\
         <field var='server' label='Server'><value>jmp.example.auth.bandwidth.com:5008</value></field></x></command></iq>",
    ));
    assert_eq!(done.status, "completed");
    assert_eq!(
        done.notes,
        [("info".to_string(), "Your SIP account was reset".to_string())]
    );
    assert_eq!(
        done.form.unwrap().field("password").unwrap().value(),
        "apple banana cherry"
    );
    let refused = Answer::of(&parse(
        "<iq xmlns='jabber:client' type='error' id='x4'><error type='cancel'>\
         <item-not-found xmlns='urn:ietf:params:xml:ns:xmpp-stanzas'/></error></iq>",
    ));
    assert_eq!(refused.error.as_deref(), Some("item-not-found"));
}
