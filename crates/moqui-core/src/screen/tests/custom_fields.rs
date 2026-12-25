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
//! A form with `auto-fields-custom` in each render mode: a record's fields, a list's columns and find options, and what a
//! user outside the groups of a limited field gets.

use moqui_lib::object::Value;

use super::saved_finds::encode;
use super::{basic, request, World};
use crate::entity::EntityFacade;
use crate::screen::serve_at;
use crate::web::WebRequest;

const ENTITY: &str = "moqui.test.TestCustomLocked";

/// What a template would run, were a label one.
const ODD_LABEL: &str = "Odd ${1 + 1} {{2 + 2}} <b>";

const SCREEN: &str = r#"<screen require-authentication="false">
    <parameter name="testId"/>
    <parameter name="at"/>
    <transition name="people"><default-response type="none"/></transition>
    <actions>
        <entity-find-one entity-name="moqui.test.TestCustomLocked" value-field="record"><field-map field-name="testId"/></entity-find-one>
        <!-- a row as a find that selects the keys has it, and one with the whole field, as a service has it -->
        <script>rows = [{testId: 'R1', testMedium: 'M1', 'customFields.weight': '9.5', 'customFields.severity': 'old', 'customFields.shut': 'value-for-few',
                'customFields.tags': '["t1","t2"]'},
            {testId: 'R2', testMedium: 'M2', customFields: {weight: '10', severity: 'low', tags: ['t2'], paid: 'Y', shut: null}}]
            // of a record that is not there yet, what the screen knows
            known = {testId: '', testTypeEnumId: 'KB', customFields: {paid: 'Y'}}</script>
    </actions>
    <widgets>
        <section name="One" condition="testId != 'list'"><widgets>
            <form-single name="Edit" map="record">
                <field name="testId"><default-field><hidden/></default-field></field>
                <field name="testTypeEnumId"><default-field title="Kind"><drop-down><option key="KA" text="Kind A"/><option key="KB" text="Kind B"/></drop-down></default-field></field>
                <auto-fields-custom entity-name="moqui.test.TestCustomLocked" options-transition="people" screen-path="${at}"/>
                <field name="submitButton"><default-field title="Save"><submit/></default-field></field>
                <field-layout><field-row><field-ref name="testId"/><field-ref name="testTypeEnumId"/></field-row><field-ref name="submitButton"/></field-layout>
            </form-single>
            <form-single name="Show" map="record">
                <field name="testTypeEnumId"><default-field title="Kind"><display/></default-field></field>
                <auto-fields-custom entity-name="moqui.test.TestCustomLocked" field-type="display"/>
            </form-single>
        </widgets></section>
        <section name="New" condition="testId == 'none'"><widgets>
            <form-single name="Known" map="known">
                <field name="testTypeEnumId"><default-field><hidden/></default-field></field>
                <auto-fields-custom entity-name="moqui.test.TestCustomLocked"/>
            </form-single>
        </widgets></section>
        <section name="Mine" condition="testId == 'R3'"><widgets>
            <form-single name="Own" map="record">
                <field name="customFields.elsewhere"><default-field title="Elsewhere"><text-line/></default-field></field>
                <field name="customFields.shut"><default-field title="Shut"><display/></default-field></field>
                <auto-fields-custom entity-name="moqui.test.TestCustomLocked"/>
            </form-single>
        </widgets></section>
        <section name="Many" condition="testId == 'list'"><widgets>
            <form-list name="Rows" list="rows" header-dialog="true" select-columns="true" saved-finds="true" show-csv-button="true">

                <field name="testId"><header-field title="Record" show-order-by="true"/><default-field><display/></default-field></field>
                <auto-fields-custom entity-name="moqui.test.TestCustomLocked"/>
                <field name="testMedium"><header-field title="Medium"/><default-field><display/></default-field></field>
            </form-list>
        </widgets></section>
    </widgets>
</screen>"#;

fn text(value: &str) -> Value {
    Value::string(value)
}

fn row(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
    let mut value = facade.make_value(entity).unwrap();
    for (name, field) in fields {
        value.set(*name, text(field));
    }
    value.create(facade).unwrap();
}

struct Site {
    dir: std::path::PathBuf,
    root: String,
    world: World,
}

impl Site {
    /// The screen with two records, and the fields `define` says.
    fn new(name: &str, define: impl Fn(&EntityFacade)) -> Self {
        Self::of(name, SCREEN, define)
    }

    fn of(name: &str, screen: &str, define: impl Fn(&EntityFacade)) -> Self {
        let dir = std::env::temp_dir().join(format!("moqui-custom-fields-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let root = dir.join("Record.xml").to_string_lossy().into_owned();
        std::fs::write(&root, screen).unwrap();
        let world = World::open("");
        world.user("ada", Some("KEEPERS"));
        world.user("bob", None);
        // in no group of a field, with the permission to administer them all
        world.user("cam", Some("FIELD_ADMIN"));
        let mut permission = world.facade.make_value("moqui.security.UserGroupPermission").unwrap();
        permission.set("userGroupPermissionId", text("FIELD_ADMIN"));
        permission.set("userGroupId", text("FIELD_ADMIN"));
        permission.set("userPermissionId", text("CUSTOM_FIELD_ADMIN"));
        permission.set("fromDate", super::stamp());
        permission.create(&world.facade).unwrap();
        define(&world.facade);
        let records = [
            (
                "R1",
                "KA",
                r#"{"weight":"9.5","severity":"old","notes":"for A","shut":"value-for-few","keeper":"bob"}"#,
            ),
            ("R2", "KB", r#"{"weight":"10","severity":"low","due":"2026-03-04"}"#),
            ("R3", "KB", "{}"),
        ];
        for (id, kind, values) in records {
            let mut record = world.facade.make_value(ENTITY).unwrap();
            for (name, value) in [("testId", id), ("testMedium", id), ("testTypeEnumId", kind)] {
                record.set(name, text(value));
            }
            record.set(
                "customFields",
                moqui_lib::json::from_json(&serde_json::from_str(values).unwrap()),
            );
            record.create(&world.facade).unwrap();
        }
        Self { dir, root, world }
    }

    fn send(&self, username: &str, mut request: WebRequest) -> String {
        request.set_header("authorization", basic(username));
        let page = serve_at(&self.world.factory, request, &self.root);
        let body = page.body_text();
        assert_eq!(page.status, 200, "{body}");
        assert!(!body.contains("Error rendering"), "{body}");
        body
    }

    fn get(&self, username: &str, mode: &str, query: &[(&str, &str)]) -> String {
        let mut get = request("GET", "/");
        get.query = std::iter::once(("renderMode", mode))
            .chain(query.iter().copied())
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        self.send(username, get)
    }

    /// The page as csv in a context that `username` signed in to by a new key of theirs: one for `scope` alone, or, with
    /// none, a device's.
    fn csv_by_key(&self, username: &str, scope: &str, query: &[(&str, &str)]) -> String {
        let context = self.world.factory.new_context();
        let _entered = context.enter();
        crate::user::session::set_user(username, username);
        let key = if scope.is_empty() {
            crate::user::get_device_key("a laptop")
        } else {
            crate::user::get_scoped_key(scope, "a client")
        };
        crate::user::login_user_key_for(&key.unwrap(), scope).unwrap();
        let parameters = query.iter().map(|(name, value)| ((*name).to_string(), text(value)));
        let output = crate::screen::make_render(&self.world.factory)
            .root_screen(self.root.clone())
            .screen_path("/")
            .render_mode("csv")
            .parameters(parameters.collect())
            .render()
            .unwrap();
        assert_eq!(output.status, 200, "{}", output.body_text());
        output.body_text()
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A definition: its key, its label, its type and its other values.
type Definition<'a> = (&'a str, &'a str, &'a str, &'a [(&'a str, &'a str)]);

fn define(facade: &EntityFacade) {
    let fields: &[Definition<'_>] = &[
        (
            "weight",
            "Weight",
            "CftDecimal",
            &[("isRequired", "Y"), ("isFilter", "Y"), ("showInList", "Y")],
        ),
        (
            "severity",
            "Severity",
            "CftChoice",
            &[("isFilter", "Y"), ("showInList", "Y"), ("defaultValue", "low")],
        ),
        (
            "notes",
            "Notes",
            "CftText",
            &[
                ("isRequired", "Y"),
                ("typeFieldName", "testTypeEnumId"),
                ("help", "For ${testId}"),
            ],
        ),
        ("due", "Due", "CftDate", &[]),
        ("odd", ODD_LABEL, "CftText", &[]),
        ("keeper", "Keeper", "CftUser", &[]),
        (
            "shut",
            "Shut",
            "CftText",
            &[("limitToGroups", "Y"), ("showInList", "Y"), ("isFilter", "Y")],
        ),
        ("tags", "Tags", "CftChoices", &[("showInList", "Y")]),
        ("paid", "Paid", "CftYesNo", &[("showInList", "Y"), ("isFilter", "Y")]),
        ("story", "Story", "CftLongText", &[("maxLength", "900")]),
        ("page", "Page", "CftLink", &[]),
        ("elsewhere", "Elsewhere", "CftText", &[]),
        ("ended", "Ended", "CftText", &[("thruDate", "2020-01-01 00:00:00")]),
    ];
    for (at, (key, label, kind, more)) in fields.iter().enumerate() {
        let at = at.to_string();
        let mut values = vec![
            ("customFieldId", *key),
            ("entityName", ENTITY),
            ("fieldKey", *key),
            ("label", *label),
            ("fieldTypeEnumId", *kind),
            ("sequenceNum", at.as_str()),
        ];
        values.extend_from_slice(more);
        row(facade, "moqui.entity.CustomField", &values);
    }
    for (field, value, label, more) in [
        ("severity", "low", "Low", None),
        ("severity", "high", "High", None),
        ("severity", "old", "Old one", Some(("thruDate", "2020-01-01 00:00:00"))),
        (
            "severity",
            "older",
            "Older one",
            Some(("thruDate", "2020-01-01 00:00:00")),
        ),
        ("tags", "t1", "Tag one", None),
        ("tags", "t2", "Tag two", None),
    ] {
        let mut values = vec![("customFieldId", field), ("optionValue", value), ("label", label)];
        values.extend(more);
        row(facade, "moqui.entity.CustomFieldOption", &values);
    }
    row(
        facade,
        "moqui.entity.CustomFieldRecordType",
        &[("customFieldId", "notes"), ("typeValue", "KA")],
    );
    row(
        facade,
        "moqui.entity.CustomFieldScreen",
        &[("customFieldId", "elsewhere"), ("screenPath", "other/Screen")],
    );
    row(
        facade,
        "moqui.entity.CustomFieldUserGroup",
        &[
            ("customFieldId", "shut"),
            ("userGroupId", "KEEPERS"),
            ("mayChange", "N"),
        ],
    );
}

/// The part of an html page from the element with `id` to `end`.
fn part<'a>(html: &'a str, id: &str, end: &str) -> &'a str {
    let start = html
        .find(&format!("id=\"{id}\""))
        .unwrap_or_else(|| panic!("no {id}: {html}"));
    let until = html[start..].find(end).map_or(html.len(), |at| start + at);
    &html[start..until]
}

/// The custom fields that have an input or a display in `form`, by key in the order shown.
fn keys(form: &str) -> Vec<&str> {
    form.split("<label for=\"")
        .skip(1)
        .filter_map(|label| label.split('"').next()?.split_once("_customFields."))
        .map(|(_, key)| key)
        .collect()
}

#[test]
fn a_records_form_has_the_custom_fields_of_its_user() {
    let site = Site::new("record", define);
    let html = site.get("ada", "html", &[("testId", "R1")]);
    let edit = part(&html, "Edit", "</form>");
    let all = [
        "weight", "severity", "notes", "due", "odd", "keeper", "shut", "tags", "paid", "story", "page",
    ];
    // in order after the field before the element, below its row; none that ended or is for another screen
    assert_eq!(keys(edit), all, "{edit}");
    let weight = part(edit, "Edit_customFields.weight", "</div>");
    assert!(
        weight.contains("value=\"9.5\"") && weight.contains(" required"),
        "{weight}"
    );
    assert!(
        edit.find("Edit_testTypeEnumId").unwrap() < edit.find("Edit_customFields.weight").unwrap()
            && edit.find("Edit_customFields.page").unwrap() < edit.find("Edit_submitButton").unwrap(),
        "{edit}"
    );
    // an ended option is there while the record has it
    let severity = part(edit, "Edit_customFields.severity", "</select>");
    assert!(
        severity.contains("<option value=\"old\" selected>Old one</option>") && !severity.contains("Older one"),
        "{severity}"
    );
    // for one type of record: the form's type field shows it and has it required
    let rule = r#"{&quot;form&quot;:&quot;Edit&quot;,&quot;field&quot;:&quot;testTypeEnumId&quot;,&quot;operator&quot;:&quot;equals&quot;,&quot;values&quot;:[&quot;KA&quot;]}"#;
    assert!(
        edit.contains(&format!(
            "data-visible-when=\"{rule}\" data-require-when=\"{rule}\"><label for=\"Edit_customFields.notes\""
        )),
        "{edit}"
    );
    // a label and a help text are text, never run
    assert!(
        edit.contains(">Odd ${1 + 1} {{2 + 2}} &lt;b&gt;</label>") && edit.contains("title=\"For ${testId}\""),
        "{edit}"
    );
    // a user's name, and the transition that finds others
    let keeper = part(edit, "Edit_customFields.keeper", "</select>");
    assert!(
        keeper.contains(r#"data-url="/people""#) && keeper.contains("<option value=\"bob\" selected>bob</option>"),
        "{keeper}"
    );
    // seen and not changed
    assert!(
        edit.contains(">value-for-few</span>") && !edit.contains("name=\"customFields.shut\""),
        "{edit}"
    );
    // what each input started from is posted with it
    let read = part(edit, "Edit_customFieldsRead", ">").replace("&quot;", "\"");
    assert!(
        read.contains(r#""weight":"9.5""#) && read.contains(r#""due":null"#) && !read.contains("shut"),
        "{read}"
    );
    assert!(!edit.contains("customFieldsScreen"), "{edit}");
    let show = part(&html, "Show", "</form>");
    assert_eq!(keys(show), all, "{show}");
    assert!(
        show.contains(">Old one</span>") && !show.contains("name=\"customFields"),
        "{show}"
    );

    // the other type of record has no Notes where its type is not an input, and an outsider no Shut
    let html = site.get("bob", "html", &[("testId", "R2")]);
    let without = |left_out: &[&str]| {
        all.iter()
            .copied()
            .filter(|key| !left_out.contains(key))
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(part(&html, "Edit", "</form>")), without(&["shut"]), "{html}");
    assert_eq!(
        keys(part(&html, "Show", "</form>")),
        without(&["shut", "notes"]),
        "{html}"
    );
    assert!(!html.contains("Shut"), "{html}");
    // an administrator of the fields sees it, and does not change it
    let html = site.get("cam", "html", &[("testId", "R1")]);
    let edit = part(&html, "Edit", "</form>");
    assert_eq!(keys(edit), all, "{edit}");
    assert!(
        edit.contains(">value-for-few</span>") && !edit.contains("name=\"customFields.shut\""),
        "{edit}"
    );

    // a new record has the defaults, and a record without a value is not given one by being opened
    let html = site.get("ada", "html", &[("testId", "none")]);
    assert!(html.contains("<option value=\"low\" selected>Low</option>"), "{html}");
    assert!(!html.contains("customFieldsRead"), "{html}");
    // so has one the screen knows something of, by a map without the record's key, and it is asked for what is required
    let known = part(&html, "Known", "</form>");
    assert_eq!(keys(known), without(&["notes"]), "{known}");
    assert!(
        known.contains("<option value=\"low\" selected>Low</option>")
            && known.contains("<option value=\"Y\" selected>Yes</option>")
            && part(known, "Known_customFields.weight", "</div>").contains(" required"),
        "{known}"
    );
    // nor asked for a required one, but by the type field that would make it so; and the element may name the screen
    let html = site.get("ada", "html", &[("testId", "R3"), ("at", "other/Screen")]);
    assert!(!html.contains("<option value=\"low\" selected>"), "{html}");
    let edit = part(&html, "Edit", "</form>");
    let weight = part(edit, "Edit_customFields.weight", "</div>");
    assert!(
        !weight.contains(" required") && edit.contains("data-require-when="),
        "{edit}"
    );
    assert!(
        keys(edit).contains(&"elsewhere") && edit.contains("name=\"customFieldsScreen\""),
        "{edit}"
    );
    assert!(edit.contains("value=\"other/Screen\""), "{edit}");
    // the form's own fields are posted with what they started from too: one for another screen, and one it only shows
    let read = part(part(&html, "Own", "</form>"), "Own_customFieldsRead", ">").replace("&quot;", "\"");
    assert!(
        read.contains(r#""elsewhere":null"#) && read.contains(r#""shut":null"#) && read.contains(r#""weight":null"#),
        "{read}"
    );

    let qvt = site.get("ada", "qvt", &[("testId", "R1")]);
    assert!(
        qvt.contains("'customFields.weight':'9.5'")
            && qvt.contains("v-model=\"formProps.fields['customFields.weight']\""),
        "{qvt}"
    );
    super::qvt::assert_compiles(&["custom fields".to_string()], &[qvt]);
    let tui = site.get("ada", "tui", &[("testId", "R1")]);
    assert!(tui.contains("customFieldsRead"), "{tui}");
    assert!(
        tui.contains(r#""requireWhen":{"field":"testTypeEnumId","value":"KA"},"t":"field","title":"Notes""#)
            && tui.contains(r#""title":"Odd ${1 + 1} {{2 + 2}} <b>""#),
        "{tui}"
    );
}

#[test]
fn a_list_has_the_custom_fields_as_columns_find_options_and_choices() {
    let site = Site::new("list", define);
    let list = [("testId", "list")];
    // both shapes of a row, each value by its label; what was found by is not the value of a row
    let found_by = [
        ("testId", "list"),
        ("customFields.shut", "onl"),
        ("customFields.severity", "high"),
    ];
    assert_eq!(
        site.get("ada", "csv", &found_by).trim_start_matches('\u{FEFF}'),
        "Record,Weight,Severity,Shut,Tags,Paid,Medium\n\
         R1,9.5,Old one,value-for-few,\"Tag one, Tag two\",,M1\n\
         R2,10,Low,,Tag two,Yes,M2\n"
    );
    // whoever's columns were kept before: an administrator's are not another's
    for (name, has) in [("bob", false), ("cam", true), ("bob", false), ("ada", true)] {
        let page = site.get(name, "csv", &list);
        let shut = if has { "Shut," } else { "" };
        assert_eq!(
            page.lines().next(),
            Some(format!("\u{FEFF}Record,Weight,Severity,{shut}Tags,Paid,Medium").as_str())
        );
        assert_eq!(page.contains("value-for-few"), has, "{name}: {page}");
    }
    // nor are they that administrator's by a narrow credential, as an MCP client's when an agent reads the page
    for (scope, has) in [("tasks", false), ("", true), ("tasks", false)] {
        let page = site.csv_by_key("cam", scope, &list);
        assert_eq!(page.contains("Shut,"), has, "by a key of {scope:?}: {page}");
        assert_eq!(page.contains("value-for-few"), has, "by a key of {scope:?}: {page}");
    }
    // the list is kept for its fields, and a new definition is there at once
    let late = [
        ("customFieldId", "late"),
        ("entityName", ENTITY),
        ("fieldKey", "late"),
        ("label", "Late"),
        ("fieldTypeEnumId", "CftText"),
        ("showInList", "Y"),
    ];
    let first_line = |name: &str| {
        let page = site.get(name, "csv", &list);
        page.lines().next().unwrap_or_default().to_string()
    };
    assert!(!first_line("ada").contains("Late"));
    row(&site.world.facade, "moqui.entity.CustomField", &late);
    assert!(first_line("ada").ends_with("Shut,Tags,Paid,Late,Medium"));
    assert!(first_line("bob").ends_with("Severity,Tags,Paid,Late,Medium"));

    let html = site.get("ada", "html", &list);
    let options = part(&html, "Rows_hdialog", "</dialog>");
    assert_eq!(keys(options), ["weight", "severity", "shut", "paid"], "{options}");
    assert!(
        options.contains("name=\"customFields.weight_from\"") && options.contains(">Older one</option>"),
        "{options}"
    );
    let hidden = part(&html, "hidden", "id=\"column_0\"");
    assert!(
        hidden.contains("customFields.notes") && !hidden.contains("customFields.weight"),
        "{hidden}"
    );
    let html = site.get("bob", "html", &list);
    assert!(
        !html.contains("customFields.shut") && !html.contains("value-for-few"),
        "{html}"
    );

    // the user's own columns, one of them a field that is not in lists by itself
    let tree = r#"[{"id":"column_0","order":0,"children":[{"id":"testId","order":0}]},
        {"id":"column_1","order":1,"children":[{"id":"customFields.notes","order":0},{"id":"customFields.shut","order":1}]}]"#;
    let mut post = super::forms::form_post(
        "/formSelectColumns",
        &format!("formLocation=Rows&SaveColumns=Save&columnsTree={}", encode(tree)),
    );
    post.set_header("authorization", basic("ada"));
    assert_eq!(serve_at(&site.world.factory, post, &site.root).status, 302);
    assert_eq!(
        site.get("ada", "csv", &list).lines().next(),
        Some("\u{FEFF}Record,Notes,Shut")
    );

    // a saved find has the condition on a custom field, and its find options show it
    let mut post = super::forms::form_post(
        "/formSaveFind",
        "formLocation=Rows&customFields.severity=low&_findDescription=Low",
    );
    post.set_header("authorization", basic("ada"));
    let response = serve_at(&site.world.factory, post, &site.root);
    let location = response.header("location").unwrap_or_default().to_string();
    let id = location
        .split("formListFindId=")
        .nth(1)
        .and_then(|rest| rest.split('&').next())
        .unwrap_or_default();
    let html = site.get("ada", "html", &[("testId", "list"), ("formListFindId", id)]);
    assert!(
        part(&html, "Rows_hdialog", "</dialog>").contains("<option value=\"low\" selected>Low</option>"),
        "{location}: {html}"
    );
}

#[test]
fn without_definitions_a_form_is_as_without_the_element() {
    let mut site = Site::new("none", |_| {});
    let factory = &site.world.factory;
    let screens = crate::screen::ScreenFacade::of(factory);
    let def = screens.screen_def(factory, &site.root).unwrap();
    let macros = "framework/template/screen/ScreenQvt.js";
    let eligibility = crate::screen::statics::eligibility_of(&screens, factory, &def, macros, true);
    assert!(
        eligibility
            .reasons
            .iter()
            .any(|reason| reason.contains("custom fields")),
        "one template for all users: {eligibility:?}"
    );

    let elsewhere = site.dir.join("Recard.xml");
    std::fs::write(&elsewhere, without_elements(SCREEN)).unwrap();
    let mut pages = Vec::new();
    for root in [site.root.clone(), elsewhere.to_string_lossy().into_owned()] {
        site.root = root;
        for (id, mode) in [("R1", "html"), ("R1", "qvt"), ("list", "csv"), ("list", "tui")] {
            let page = site.get("ada", mode, &[("testId", id)]).replace("Recard", "Record");
            // the session's token is another in each request
            let pieces: Vec<&str> = page.split("name=\"moquiSessionToken\" value=\"").collect();
            pages.push(
                pieces
                    .iter()
                    .enumerate()
                    .map(|(at, piece)| if at == 0 { piece } else { &piece[40..] })
                    .collect::<String>(),
            );
        }
    }
    let (with, without) = pages.split_at(4);
    assert_eq!(with, without);
    assert!(with[0].contains("Edit_testTypeEnumId"), "{}", with[0]);
}

fn without_elements(screen: &str) -> String {
    screen
        .lines()
        .filter(|line| !line.contains("<auto-fields-custom "))
        .collect::<Vec<_>>()
        .join("\n")
}

const WIDGET: &str = r#"<screen require-authentication="false">
    <parameter name="testId"/><parameter name="locked"/>
    <transition name="storeFields"><actions><set field="stored" from="true"/></actions><default-response url="."/></transition>
    <actions><entity-find-one entity-name="moqui.test.TestCustomLocked" value-field="record"><field-map field-name="testId"/></entity-find-one></actions>
    <widgets>
        <label text="before"/>
        <custom-fields id="Extra" entity-name="moqui.test.TestCustomLocked" record="record" transition="storeFields" read-only="${locked == 'Y'}"/>
        <label text="after"/>
    </widgets>
</screen>"#;

#[test]
fn the_widget_shows_a_records_fields_and_a_dialog_that_changes_them() {
    let site = Site::of("widget", WIDGET, |facade| {
        define(facade);
        let mut record = facade.make_value(ENTITY).unwrap();
        record.set("testId", text("R4"));
        let values = r#"{"page":"https://example.com/a","shut":"value-for-few"}"#;
        record.set(
            "customFields",
            moqui_lib::json::from_json(&serde_json::from_str(values).unwrap()),
        );
        record.create(facade).unwrap();
    });
    let html = site.get("ada", "html", &[("testId", "R4")]);
    let values = part(&html, "ExtraValues", "</form>");
    // two on a line, the link as one, and a field for another type of record left out
    assert_eq!(values.matches("class=\"field-row\"").count(), 5, "{values}");
    assert!(
        values.contains("href=\"https://example.com/a\"") && !values.contains("Notes"),
        "{values}"
    );
    let form = part(&html, "ExtraForm", "</form>");
    assert!(
        form.contains("action=\"/storeFields\"")
            && form.contains("name=\"testId\" id=\"ExtraForm_testId\" value=\"R4\"")
            && form.contains("name=\"customFields.page\"")
            && !form.contains("name=\"customFields.shut\""),
        "{form}"
    );
    assert_eq!(form.matches("name=\"lastUpdatedStamp\"").count(), 1, "{form}");
    assert_eq!(form.matches("name=\"customFieldsRead\"").count(), 1, "{form}");

    let qvt = site.get("bob", "qvt", &[("testId", "R4")]);
    assert!(
        qvt.contains("<m-container-dialog id=\"ExtraEdit\"") && !qvt.contains("Shut") && !qvt.contains("value-for-few"),
        "{qvt}"
    );
    super::qvt::assert_compiles(&["custom fields widget".to_string()], &[qvt]);
    let tui = site.get("ada", "tui", &[("testId", "R4")]);
    assert!(
        tui.contains(r#""title":"Shut","w":{"kind":"display","text":"value-for-few"}"#) && tui.contains("ExtraForm"),
        "{tui}"
    );

    // read only, and a record that is not there
    let html = site.get("ada", "html", &[("testId", "R4"), ("locked", "Y")]);
    assert!(html.contains("ExtraValues") && !html.contains("ExtraEdit"), "{html}");
    let csv = site.get("ada", "csv", &[("testId", "R4")]);
    assert_eq!(csv.trim_start_matches('\u{FEFF}').trim(), "");
    let none = site.get("ada", "html", &[("testId", "no")]);
    assert!(none.contains("after") && !none.contains("Extra"), "{none}");
}

/// What one render says of the fields: a mark, text for an input, the input that has the record's type, and none at all.
#[test]
fn a_form_says_for_one_render_which_fields_are_required_and_read_only() {
    let screen = r#"<screen require-authentication="false">
        <parameter name="testId"/><parameter name="marked"/><parameter name="locked"/><parameter name="hidden"/>
        <actions><entity-find-one entity-name="moqui.test.TestCustomLocked" value-field="record"><field-map field-name="testId"/></entity-find-one></actions>
        <widgets><form-single name="Edit" map="record">
            <field name="testId"><default-field><hidden/></default-field></field>
            <field name="kind"><conditional-field condition="true" title="Kind"><drop-down><option key="KA"/><option key="KB"/></drop-down></conditional-field>
                <default-field><ignored/></default-field></field>
            <auto-fields-custom entity-name="moqui.test.TestCustomLocked" condition="hidden != 'Y'" type-field="kind"
                    required-fields="${marked}" read-only-fields="${locked}"/>
        </form-single></widgets></screen>"#;
    let site = Site::of("marks", screen, define);
    let edit = |query: &[(&str, &str)]| part(&site.get("ada", "html", query), "Edit", "</form>").to_string();
    let plain = edit(&[("testId", "R2")]);
    assert!(!plain.contains(" *</label>"), "{plain}");
    let form = edit(&[
        ("testId", "R2"),
        ("marked", "customFields.due, weight,nosuch"),
        ("locked", "customFields.severity"),
    ]);
    let due = part(&form, "Edit_customFields.due", "</div>");
    assert!(form.contains("Due *</label>") && !due.contains(" required"), "{form}");
    assert!(
        !form.contains("name=\"customFields.severity\"") && form.contains("Low"),
        "{form}"
    );
    // a field that is only shown is none that the form gives back
    let read = part(&form, "Edit_customFieldsRead", ">");
    assert!(read.contains("weight") && !read.contains("severity"), "{read}");
    // the notes are for another type than the record's: its input shows them
    let rule = r#"&quot;field&quot;:&quot;kind&quot;,&quot;operator&quot;:&quot;equals&quot;,&quot;values&quot;:[&quot;KA&quot;]"#;
    assert!(
        form.contains("name=\"customFields.notes\"") && form.contains(rule),
        "{form}"
    );
    let none = edit(&[("testId", "R2"), ("hidden", "Y")]);
    assert!(!none.contains("customFields"), "{none}");
}

/// The form of an action on the selected rows of a list is there with the custom fields and without any, also in a list that
/// is made anew for its user, as one with custom fields of its own is.
#[test]
fn the_form_of_a_row_selection_has_custom_fields() {
    let screen = |of_list: &str| {
        format!(
            r#"<screen require-authentication="false">
        <transition name="change"><default-response url="."/></transition>
        <actions><script>rows = [{{testId: 'R1'}}]; many = {{testId: '_many'}}</script></actions>
        <widgets><form-list name="Rows" list="rows" skip-form="true">
            <row-selection id-field="testId" parameter="ids" list-mode="true">
                <action><dialog button-text="Change all"/><form-single name="Bulk" transition="change" map="many">
                    <field name="testMedium"><default-field title="Medium"><text-line/></default-field></field>
                    <auto-fields-custom entity-name="moqui.test.TestCustomLocked"/>
                </form-single></action>
            </row-selection>
            <field name="testId"><default-field title="Record"><display/></default-field></field>{of_list}
        </form-list></widgets></screen>"#
        )
    };
    let columns = r#"<auto-fields-custom entity-name="moqui.test.TestCustomLocked"/>"#;
    // one world at a time
    for (name, of_list) in [("bulk", ""), ("bulk-columns", columns)] {
        let site = Site::of(name, &screen(of_list), define);
        for mode in ["qvt", "tui"] {
            let page = site.get("ada", mode, &[]);
            // what a form of one record started from is in none of a list
            assert!(
                page.contains("customFieldsRead") && page.contains("customFields.due") && page.contains("Medium"),
                "{name} {mode}: {page}"
            );
        }
    }
    let site = Site::of("bulk-none", &screen(columns), |_| {});
    for mode in ["qvt", "tui"] {
        let page = site.get("ada", mode, &[]);
        assert!(
            page.contains("Medium") && !page.contains("customFields"),
            "{mode}: {page}"
        );
    }
}

/// Of a field limited to a group that may not change it, its members and an administrator of the fields get the value and
/// no Edit, and others nothing.
#[test]
fn the_widget_is_nothing_with_no_field_to_show_and_has_no_edit_with_none_to_change() {
    let site = Site::of("limits", WIDGET, |facade| {
        let shut = [
            ("customFieldId", "shut"),
            ("entityName", ENTITY),
            ("fieldKey", "shut"),
            ("label", "Shut"),
            ("fieldTypeEnumId", "CftText"),
            ("limitToGroups", "Y"),
        ];
        row(facade, "moqui.entity.CustomField", &shut);
        let keepers = [
            ("customFieldId", "shut"),
            ("userGroupId", "KEEPERS"),
            ("mayChange", "N"),
        ];
        row(facade, "moqui.entity.CustomFieldUserGroup", &keepers);
    });
    let record = [("testId", "R1")];
    for name in ["ada", "cam"] {
        let html = site.get(name, "html", &record);
        assert!(
            html.contains(">value-for-few</span>") && !html.contains("ExtraEdit"),
            "{name}: {html}"
        );
    }
    assert_eq!(
        site.get("bob", "html", &record).replace(char::is_whitespace, ""),
        "<span>before</span><span>after</span>"
    );
}

#[test]
fn a_widget_with_no_record_is_an_error_that_names_its_line() {
    let site = Site::of("wrong", &WIDGET.replace("record=\"record\"", ""), |_| {});
    let page = serve_at(&site.world.factory, request("GET", "/"), &site.root);
    assert_eq!(page.status, 500);
    let screens = crate::screen::ScreenFacade::of(&site.world.factory);
    let error = screens.screen_def(&site.world.factory, &site.root).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Record.xml:7: entity-name and record are required"),
        "{error}"
    );
}
