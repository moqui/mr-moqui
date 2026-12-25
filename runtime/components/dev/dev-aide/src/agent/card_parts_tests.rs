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

use super::changed;

fn said(old: Option<&str>, new: &str) -> Vec<String> {
    changed(old, new).unwrap().iter().map(super::Part::said).collect()
}

/// Each part whose own text differs is named with what of it does, and the parts that came and went; one that only moved in
/// the text, or a comment, is none.
#[test]
fn every_part_that_changes_is_named() {
    let old = r#"<services>
        <service verb="get" noun="Order"><in-parameters><parameter name="orderId"/></in-parameters>
            <actions><script>ec.a();</script></actions></service>
        <service verb="find" noun="Order"><actions><log message="x"/></actions></service>
        <service verb="old" noun="Order"/></services>"#;
    let new = r#"<services><!-- the orders -->
        <service verb="get" noun="Order"><in-parameters><parameter name="orderId" required="true"/>
                <parameter name="partSeqId"/></in-parameters>
            <actions><script>ec.b();</script></actions></service>
        <service verb="find" noun="Order" authenticate="false">
            <actions><log message="x"/></actions></service>
        <service verb="new" noun="Order"/></services>"#;
    assert_eq!(
        said(Some(old), new),
        [
            "service get#Order: its script changed",
            "parameter orderId of service get#Order: its attributes changed",
            "+ parameter partSeqId of service get#Order",
            "service find#Order: its attributes changed",
            "+ service new#Order",
            "− service old#Order",
        ]
    );
    assert!(said(Some(old), old).is_empty());
}

/// A screen's own script, a transition's and a form's columns are each its own; an entity's part goes without the entity's
/// name, which the card gives beside it.
#[test]
fn a_screens_and_an_entitys_parts() {
    let old = r#"<screen><transition name="save"><service-call name="a.b#C"/><default-response url="."/></transition>
        <actions><set field="a" from="1"/></actions>
        <widgets><section name="S"><widgets><form-list name="L"><field name="x"/></form-list></widgets></section>
            <link url="a"/></widgets></screen>"#;
    let new = old
        .replace("a.b#C", "a.b#D")
        .replace("from=\"1\"", "from=\"2\"")
        .replace("<link url=\"a\"/>", "<link url=\"b\"/>")
        .replace(
            "<field name=\"x\"/>",
            "<field name=\"x\"><default-field title=\"X\"/></field>",
        );
    assert_eq!(
        said(Some(old), &new),
        [
            "its script and content changed",
            "transition save: its script changed",
            "field x of form L: its content changed",
        ]
    );
    let old = r#"<entities><entity entity-name="Order" package="a"><field name="id" type="id" is-pk="true"/></entity></entities>"#;
    let new = old
        .replace("type=\"id\"", "type=\"id-long\"")
        .replace("package=\"a\"", "package=\"a\" cache=\"true\"");
    assert_eq!(
        said(Some(old), &new),
        ["its attributes changed", "field id: its attributes changed"]
    );
}

/// What a screen extension adds beside a field is named with it, in a new file too.
#[test]
fn an_extensions_transitions_and_actions_are_named() {
    let new = r#"<screen-extend><transition name="send"><service-call name="a.b#C"/></transition>
        <actions-extend type="insert"><set field="a" from="1"/></actions-extend>
        <form-single name="Edit"><field name="due"/></form-single></screen-extend>"#;
    assert_eq!(
        said(None, new),
        ["its script changed", "+ transition send", "+ field due of form Edit"]
    );
}
