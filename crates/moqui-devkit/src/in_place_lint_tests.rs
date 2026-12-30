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

/// `value=""` on a parameter of an answer or a link is said, as it is the context's value of that name and takes nothing away. One
/// with a `from`, one with neither (the value of the context, as meant), and a declared parameter of a screen are not.
#[test]
fn a_parameter_of_an_answer_with_an_empty_value_fails() {
    let text = r#"<screen>
    <parameter name="taskId" value=""/>
    <transition name="save">
        <default-response url="."><parameter name="taskId"/><parameter name="reviewId" value=""/></default-response>
        <error-response url="."><parameter name="reviewId" from="null"/><parameter name="step" value="" from="next"/></error-response>
    </transition>
    <widgets><container>
        <link url="." text="All"><parameter name="step" value="1"/><parameter name="view" value="" from=""/></link>
    </container></widgets>
</screen>"#;
    let file = crate::screen_lint::lint_screen_text(std::path::Path::new("Empty.xml"), text)
        .unwrap()
        .unwrap();
    let found: Vec<(u32, &str)> = file
        .empty_parameters
        .iter()
        .map(|(line, detail)| (*line, detail.split(':').next().unwrap_or_default()))
        .collect();
    assert_eq!(
        found,
        [
            (4, "<default-response> parameter reviewId"),
            (8, "<link> parameter view")
        ]
    );
    let said = "Empty.xml:4 <default-response> parameter reviewId: value=\"\" is no value, so it is reviewId from the context; \
                from=\"null\" takes it away";
    let report = crate::screen_lint::ScreenLintReport {
        files: vec![file],
        ..Default::default()
    };
    assert!(
        report.failures().iter().any(|failure| failure == said),
        "{:?}",
        report.failures()
    );
}

/// A name in a list's `key-fields` is a field of the list, or of the one it extends in another file, that the user does not fill. A
/// field for finding in the list's head does not count as filled; a list with fields of a service is not checked for one it lacks.
#[test]
fn a_key_field_that_no_row_is_known_by_fails() {
    let list = r#"<screen><widgets>
    <form-list name="Steps" list="steps" key-fields="stepId, note,place"><field name="stepId"><header-field><text-find/></header-field><default-field><hidden/></default-field></field>
        <field name="note"><default-field><text-line/></default-field></field></form-list>
    <form-list name="Further" extends="component://acme/template/Forms.xml#Base" list="steps" key-fields="baseId,stepId"/>
    <form-list name="Gone" extends="component://acme/template/None.xml#Base" list="steps" key-fields="anyId"/>
    <form-list name="Auto" list="steps" key-fields="autoId"><auto-fields-service service-name="acme.Steps.update#Step"/></form-list>
</widgets></screen>"#;
    let forms = r#"<screen><widgets><form-list name="Base" list="steps"><field name="baseId"><default-field><display/></default-field></field></form-list></widgets></screen>"#;
    let failures = failures_with(
        "keys",
        &[("screen/Steps.xml", list), ("template/Forms.xml", forms)],
        "key-fields",
    );
    let found: Vec<&str> = failures
        .iter()
        .filter_map(|failure| failure.rsplit_once("Steps.xml:").map(|(_, rest)| rest))
        .collect();
    assert_eq!(
        found,
        [
            "2 form-list Steps key-fields note: the user may change it; a key field is hidden or a display",
            "2 form-list Steps key-fields place: it is no field of the list, so no row has it",
            "4 form-list Further key-fields stepId: it is no field of the list, so no row has it",
        ]
    );
}

/// The bulk action findings of a component `acme` with these files, below its directory.
fn bulk_failures(test: &str, files: &[(&str, &str)]) -> Vec<String> {
    failures_with(test, files, "bulk action")
}

/// The failures that say `what` of a component `acme` with these files.
fn failures_with(test: &str, files: &[(&str, &str)], what: &str) -> Vec<String> {
    let dir = std::env::temp_dir().join(format!("moqui-bulk-{test}-{}", std::process::id()));
    for (path, text) in files {
        let path = dir.join("acme").join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let report = crate::screen_lint::lint_screens(std::slice::from_ref(&dir)).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    report
        .failures()
        .into_iter()
        .filter(|failure| failure.contains(what))
        .collect()
}

/// A bulk action's field with the name of a parameter of its screen fails where the answer is the screen: one of the file's own
/// transition, and one that a transition-include has from another file. A hidden field, a name of the form's own, an answer that
/// is another screen, and a transition that sets the name itself do not.
#[test]
fn a_bulk_field_named_as_a_parameter_of_its_list_fails() {
    let cases = r#"<screen>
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
</screen>"#;
    let parts = r#"<screen>
    <transition name="shared"><default-response url="."/></transition>
    <transition name="kept"><actions><script>ec.context.put('assigneePartyId', null)</script></actions><default-response url="."/></transition>
</screen>"#;
    let failures = bulk_failures("named", &[("screen/Cases.xml", cases), ("template/Parts.xml", parts)]);
    assert_eq!(failures.len(), 2, "{failures:#?}");
    assert!(failures[0].contains("Cases.xml:12 bulk action Assign: its field assigneePartyId"));
    assert!(failures[0].contains("such as toAssigneePartyId"));
    assert!(failures[1].contains("Cases.xml:18 bulk action Shared: its field assigneePartyId"));
}

/// A name counts as set by the transition only where it is: not for a parameter or `set` that hands the value sent on, a name
/// in quotes that is not written to the context, a script's own `const` or another object's property. A response with no url
/// answers with the screen, one of another type does not.
#[test]
fn a_transition_that_hands_the_value_on_does_not_set_it() {
    let failing = [
        r#"<transition name="bulk"><default-response url="."><parameter name="owner" from="owner"/></default-response></transition>"#,
        r#"<transition name="bulk"><actions><set field="owner" from="owner || null"/></actions><default-response url="."/></transition>"#,
        r#"<transition name="bulk"><actions><script>rows.push('owner')</script></actions><default-response url="."/></transition>"#,
        r#"<transition name="bulk"><actions><script>const owner = 1; row.owner = 2</script></actions><default-response url="."/></transition>"#,
        r#"<transition name="bulk"><default-response/></transition>"#,
    ];
    let passing = [
        r#"<transition name="bulk"><default-response url="."><parameter name="owner" from="kept.owner"/></default-response></transition>"#,
        r#"<transition name="bulk"><actions><script>owner = null</script></actions><default-response url="."/></transition>"#,
        r#"<transition name="bulk"><actions><script>context.owner = null</script></actions><default-response url="."/></transition>"#,
        r#"<transition name="bulk"><actions><script>for (const name of ['owner', 'stage']) ec.context.put(name, kept[name])</script></actions><default-response url="."/></transition>"#,
        r#"<transition name="bulk"><actions><script>ec.context.putAll({owner: null})</script></actions><default-response url="."/></transition>"#,
        r#"<transition name="bulk"><default-response type="none"/></transition>"#,
        r#"<transition name="bulk"><default-response type="screen-last"/></transition>"#,
    ];
    let found = |transition: &str| {
        let text = format!(
            r#"<screen><parameter name="owner"/>{transition}<widgets><form-list name="List" list="rows">
            <row-selection id-field="id" parameter="ids"><action><form-single name="Assign" transition="bulk">
            <field name="owner"><default-field><text-line/></default-field></field></form-single></action></row-selection>
            </form-list></widgets></screen>"#
        );
        crate::screen_lint::lint_screen_text(std::path::Path::new("List.xml"), &text)
            .unwrap()
            .unwrap()
            .bulk_parameters
            .len()
    };
    for transition in failing {
        assert_eq!(found(transition), 1, "{transition}");
    }
    for transition in passing {
        assert_eq!(found(transition), 0, "{transition}");
    }
}

/// The fields and the transition a bulk form has from the form it extends count as its own; a field it writes again is its own.
#[test]
fn a_bulk_form_has_the_fields_of_the_form_it_extends() {
    let list = r#"<screen>
    <parameter name="owner"/><parameter name="stage"/>
    <transition name="bulk"><default-response url="."/></transition>
    <widgets><form-list name="List" list="rows"><row-selection id-field="id" parameter="ids">
        <action><form-single name="Assign" extends="component://acme/template/Forms.xml#Assign">
            <field name="stage"><default-field><hidden/></default-field></field>
        </form-single></action>
    </row-selection></form-list></widgets>
</screen>"#;
    let forms = r#"<screen><widgets>
    <form-single name="Base"><field name="owner"><default-field><text-line/></default-field></field></form-single>
    <form-single name="Assign" extends="Base" transition="bulk"><field name="stage"><default-field><text-line/></default-field></field></form-single>
</widgets></screen>"#;
    let failures = bulk_failures("extends", &[("screen/List.xml", list), ("template/Forms.xml", forms)]);
    assert_eq!(failures.len(), 1, "{failures:#?}");
    assert!(failures[0].contains("List.xml:5 bulk action Assign: its field owner"));
}

/// A list in a section that a screen includes, through another section too, is checked with that screen's parameters and
/// transitions, and said once at the form; a section the screen does not include is not.
#[test]
fn a_bulk_action_of_an_included_section_is_checked_with_the_including_screen() {
    let screen = r#"<screen>
    <parameter name="owner"/>
    <transition name="bulk"><default-response url="."/></transition>
    <widgets><section-include name="Page" location="component://acme/template/Page.xml"/></widgets>
</screen>"#;
    let page = r#"<screen><widgets>
    <section name="Page"><widgets><section-include name="Rows" location="component://acme/template/Lists.xml"/></widgets></section>
    <section name="Other"><widgets><section-include name="More" location="component://acme/template/Lists.xml"/></widgets></section>
</widgets></screen>"#;
    let section = |name: &str| {
        format!(
            r#"<section name="{name}"><widgets><form-list name="{name}List" list="rows"><row-selection id-field="id" parameter="ids">
        <action><form-single name="{name}Assign" transition="bulk">
            <field name="owner"><default-field><text-line/></default-field></field>
        </form-single></action></row-selection></form-list></widgets></section>
"#
        )
    };
    let lists = format!(
        "<screen><widgets>\n{}{}</widgets></screen>",
        section("Rows"),
        section("More")
    );
    let failures = bulk_failures(
        "included",
        &[
            ("screen/One.xml", screen),
            ("screen/Two.xml", screen),
            ("template/Page.xml", page),
            ("template/Lists.xml", &lists),
        ],
    );
    assert_eq!(failures.len(), 1, "{failures:#?}");
    assert!(failures[0].contains(
        "Lists.xml:4 bulk action RowsAssign: its field owner is a parameter of One.xml, which includes the section"
    ));
}
