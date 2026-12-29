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

/// `update-in-place` where the browser is sent a template without values is said with the attributes that do nothing; on a
/// screen that is static in another mode only it counts.
#[test]
fn update_in_place_on_a_server_static_screen_is_reported() {
    let found = |attributes: &str| {
        let text = format!("<screen {attributes}><widgets><label text=\"x\"/></widgets></screen>");
        let file = crate::screen_lint::lint_screen_text(std::path::Path::new("Static.xml"), &text)
            .unwrap()
            .unwrap();
        file.unknown_attributes
            .iter()
            .filter(|(_, detail)| detail.contains("update-in-place"))
            .count()
    };
    assert_eq!(found(r#"update-in-place="true" server-static="qvt""#), 1);
    assert_eq!(found(r#"update-in-place="false" server-static="vue,all""#), 1);
    assert_eq!(found(r#"update-in-place="true" server-static="vue,qvue""#), 0);
    assert_eq!(found(r#"update-in-place="true""#), 0);
}

/// A bulk action's field with the name of a parameter of its screen fails where the answer is the screen: one of the file's own
/// transition, and one that a transition-include has from another file. A hidden field, a name of the form's own, an answer that
/// is another screen, and a transition that sets the name itself do not.
#[test]
fn a_bulk_field_named_as_a_parameter_of_its_list_fails() {
    let dir = std::env::temp_dir().join(format!("moqui-bulk-{}", std::process::id()));
    let (screen, template) = (dir.join("acme/screen"), dir.join("acme/template"));
    std::fs::create_dir_all(&screen).unwrap();
    std::fs::create_dir_all(&template).unwrap();
    std::fs::write(
        screen.join("Cases.xml"),
        r#"<screen>
    <parameter name="assigneePartyId"/><parameter name="organizationPartyId"/>
    <transition name="bulk"><actions><script>const done = assigneePartyId === 'x'</script></actions><default-response url="."/></transition>
    <transition name="away"><default-response url="../Other"/><error-response url="."/></transition>
    <transition name="cleared"><default-response url="."><parameter name="assigneePartyId" from="null"/></default-response></transition>
    <transition-include name="shared" location="component://acme/template/Parts.xml"/>
    <transition-include name="kept" location="component://acme/template/Parts.xml"/>
    <widgets><form-list name="CaseList" list="cases" skip-form="true">
        <row-selection id-field="requestId" parameter="ids">
            <action><form-single name="Assign" transition="bulk">
                <field name="organizationPartyId"><default-field><hidden/></default-field></field>
                <field name="assigneePartyId"><default-field><drop-down/></default-field></field>
                <field name="toAssigneePartyId"><default-field><drop-down/></default-field></field>
            </form-single></action>
            <action><form-single name="Away" transition="away"><field name="assigneePartyId"><default-field><drop-down/></default-field></field></form-single></action>
            <action><form-single name="Cleared" transition="cleared"><field name="assigneePartyId"><default-field><drop-down/></default-field></field></form-single></action>
            <action><form-single name="Shared" transition="shared">
                <field name="assigneePartyId"><default-field><text-line/></default-field></field>
            </form-single></action>
            <action><form-single name="Kept" transition="kept"><field name="assigneePartyId"><default-field><drop-down/></default-field></field></form-single></action>
        </row-selection>
        <field name="requestId"><default-field><display/></default-field></field>
    </form-list></widgets>
</screen>"#,
    )
    .unwrap();
    std::fs::write(
        template.join("Parts.xml"),
        r#"<screen>
    <transition name="shared"><default-response url="."/></transition>
    <transition name="kept"><actions><script>ec.context.put('assigneePartyId', null)</script></actions><default-response url="."/></transition>
</screen>"#,
    )
    .unwrap();
    let report = crate::screen_lint::lint_screens(std::slice::from_ref(&dir)).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    let failures: Vec<String> = report
        .failures()
        .into_iter()
        .filter(|failure| failure.contains("bulk action"))
        .collect();
    assert_eq!(failures.len(), 2, "{failures:#?}");
    assert!(failures[0].contains("Cases.xml:12 bulk action Assign: its field assigneePartyId"));
    assert!(failures[0].contains("such as toAssigneePartyId"));
    assert!(failures[1].contains("Cases.xml:18 bulk action Shared: its field assigneePartyId"));
}
