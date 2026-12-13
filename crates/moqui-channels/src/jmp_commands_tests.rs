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

//! A command's result read for the SIP account it names, against a hand-written result in the form JMP's FAQ
//! describes (JMP-Chat2 JC3 replaces it with the bot's own).

use moqui_xmpp::commands::Form;
use moqui_xmpp::minidom::Element;

use super::sip_account;

#[test]
fn a_reset_sip_accounts_result_names_its_username_password_and_server() {
    let x: Element = "<x xmlns='jabber:x:data' type='result'><title>SIP Account Reset</title>\
        <field var='username' label='Username'><value>15550100002</value></field>\
        <field var='password' type='text-private' label='Password'><value>apple banana cherry</value></field>\
        <field var='server' label='SIP Server'><value>jmp.example.auth.bandwidth.com:5008</value></field></x>"
        .parse()
        .unwrap();
    let form = Form::parse(&x);
    assert_eq!(
        sip_account(&form),
        Some((
            "15550100002".to_string(),
            "apple banana cherry".to_string(),
            "jmp.example.auth.bandwidth.com:5008".to_string()
        ))
    );
    // by labels when the vars say nothing
    let by_label: Element = "<x xmlns='jabber:x:data' type='result'>\
        <field var='a' label='User name'><value>1555</value></field>\
        <field var='b' label='Password'><value>pw</value></field>\
        <field var='c' label='Registrar'><value>sip.example:5060</value></field></x>"
        .parse()
        .unwrap();
    assert!(sip_account(&Form::parse(&by_label)).is_some());
    // a balance's result is no SIP account
    let balance: Element =
        "<x xmlns='jabber:x:data' type='result'><field var='balance' label='Balance'><value>$5.00</value></field></x>"
            .parse()
            .unwrap();
    assert_eq!(sip_account(&Form::parse(&balance)), None);
}
