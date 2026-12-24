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

//! The parameters and fields the index expands (resolve/expand.rs): a service's from its `auto-parameters` and
//! `implements`, a form's from its `auto-fields-entity`, `auto-fields-service` and `extends`, a form's bindings by a
//! path to each service the transition reached calls, and the check of a required in-parameter nothing gives.

use super::*;
use extract::{extract, FileInfo};
use std::collections::HashSet;

const ENTITIES: &str = r#"<entities>
    <entity entity-name="Example" package="c">
        <field name="exampleId" type="id" is-pk="true"/>
        <field name="name" type="text-medium"/>
        <field name="statusId" type="id"/>
        <field name="comments" type="text-very-long"/>
    </entity>
</entities>"#;

const SERVICES: &str = r#"<services>
    <service verb="define" noun="Info" type="interface">
        <in-parameters><parameter name="infoName" required="true"/><parameter name="kind"/></in-parameters>
    </service>
    <service verb="create" noun="Thing">
        <implements service="c.ThingServices.define#Info" required="false"/>
        <in-parameters><auto-parameters entity-name="c.Example" include="nonpk"/><parameter name="extra"/></in-parameters>
    </service>
    <service verb="make" noun="Thing">
        <actions><service-call name="c.ThingServices.create#Thing"><field-map field-name="name" from="label"/>
            <field-map field-name="infoName" value="x"/></service-call></actions>
    </service>
</services>"#;

const SCREEN: &str = r#"<screen>
    <transition name="save"><service-call name="c.ThingServices.create#Thing"/><default-response url="."/></transition>
    <widgets>
        <form-single name="ByEntity" transition="save">
            <auto-fields-entity entity-name="c.Example" field-type="edit"><exclude field-name="statusId"/></auto-fields-entity>
            <field name="name"><default-field><text-line/></default-field></field>
        </form-single>
        <form-single name="ByService" transition="save"><auto-fields-service service-name="c.ThingServices.create#Thing"/></form-single>
        <form-single name="Extended" extends="ByEntity" transition="save"/>
        <form-list name="Listed" list="examples"><auto-fields-entity entity-name="c.Example"/></form-list>
    </widgets>
</screen>"#;

const SCREEN_LOCATION: &str = "component://c/screen/Things.xml";

/// The files read into a memory index, resolved.
fn index_of(files: &[(ArtifactKind, &str, &str)]) -> MemoryIndex {
    let mut index = MemoryIndex::default();
    for (kind, location, text) in files {
        read_into(&mut index, *kind, location, text);
    }
    index.resolve_all(&|_| false);
    index
}

fn path_of(location: &str) -> String {
    format!("/tmp/derive/{}", location.trim_start_matches("component://"))
}

/// `text` read as the file at `location`, in place of what the index had of it (not resolved).
fn read_into(index: &mut MemoryIndex, kind: ArtifactKind, location: &str, text: &str) {
    let path = path_of(location);
    index.artifacts.retain(|artifact| artifact.path != path);
    index.refs.retain(|(file, _)| *file != path);
    index.bindings.retain(|(file, _)| *file != path);
    let read = extract(
        &FileInfo {
            path: &path,
            location,
            component: "c",
            kind,
        },
        text,
    )
    .unwrap();
    index.take_rows(path, read);
}

fn base_files() -> Vec<(ArtifactKind, &'static str, &'static str)> {
    vec![
        (ArtifactKind::Entity, "component://c/entity/Entities.xml", ENTITIES),
        (
            ArtifactKind::Service,
            "component://c/service/c/ThingServices.xml",
            SERVICES,
        ),
        (ArtifactKind::Screen, SCREEN_LOCATION, SCREEN),
    ]
}

/// The fields of the form `name` of the screen, with each one's origin (empty: its own), in name order.
fn fields(index: &MemoryIndex, form: &str) -> Vec<(String, String)> {
    let id = format!("form:{SCREEN_LOCATION}#{form}");
    let mut found: Vec<(String, String)> = index
        .children(&id)
        .into_iter()
        .filter(|artifact| artifact.kind == "form-field")
        .map(|artifact| (artifact.id.rsplit_once('@').unwrap().1.to_string(), artifact.origin))
        .collect();
    found.sort();
    found
}

#[test]
fn auto_parameters_and_implements_give_a_service_its_parameters() {
    let index = index_of(&base_files());
    let service = "service:c.ThingServices.create#Thing";
    let mut params: Vec<(String, String, bool)> = index
        .children(service)
        .into_iter()
        .filter(|artifact| artifact.kind == "parameter")
        .map(|artifact| {
            (
                artifact.short_name.clone(),
                artifact.origin.clone(),
                artifact.summary.contains("required=true"),
            )
        })
        .collect();
    params.sort();
    assert_eq!(
        params,
        [
            // the implemented service's, not required as the implements says; the entity's non-key fields; its own
            ("comments".to_string(), "auto-parameters".to_string(), false),
            ("extra".to_string(), String::new(), false),
            ("infoName".to_string(), "implements".to_string(), false),
            ("kind".to_string(), "implements".to_string(), false),
            ("name".to_string(), "auto-parameters".to_string(), false),
            ("statusId".to_string(), "auto-parameters".to_string(), false),
        ]
    );
    // an expanded parameter is in the service's file, and a field-map to one resolves
    let name = index
        .describe("parameter:service:c.ThingServices.create#Thing@in.name")
        .unwrap();
    assert_eq!(name.path, path_of("component://c/service/c/ThingServices.xml"));
    let maps: Vec<(&str, bool)> = index
        .refs
        .iter()
        .map(|(_, row)| row)
        .filter(|row| row.to_kind == ToKind::Parameter)
        .map(|row| (row.to_name.as_str(), row.resolved))
        .collect();
    assert_eq!(maps, [("name", true), ("infoName", true)]);
}

/// An `auto-parameters` inside a Map parameter gives that parameter its entries (`row.comments`), under it; the
/// entries it declares stay its own rows, and the service's own parameters are not the entity's fields.
#[test]
fn auto_parameters_in_a_map_parameter_give_its_entries() {
    let mut files = base_files();
    files.push((
        ArtifactKind::Service,
        "component://c/service/c/RowServices.xml",
        r#"<services><service verb="take" noun="Row"><in-parameters>
            <parameter name="row" type="Map"><parameter name="name" type="Long"/>
                <auto-parameters entity-name="c.Example" include="nonpk"/><parameter name="statusId" required="true"/></parameter>
            <parameter name="plain"/>
        </in-parameters></service></services>"#,
    ));
    let index = index_of(&files);
    let row = "parameter:service:c.RowServices.take#Row@in.row";
    let mut entries: Vec<(String, String, String)> = index
        .children(row)
        .into_iter()
        .filter(|artifact| artifact.kind == "parameter")
        .map(|artifact| {
            (
                artifact.short_name.clone(),
                artifact.origin.clone(),
                artifact.summary.clone(),
            )
        })
        .collect();
    entries.sort();
    assert_eq!(
        entries,
        [
            // the entity's non-key field the parameter does not declare
            (
                "comments".to_string(),
                "auto-parameters".to_string(),
                "in text-very-long, required=false".to_string()
            ),
            // the entries it declares stay its own rows
            ("name".to_string(), String::new(), "in Long, required=false".to_string()),
            (
                "statusId".to_string(),
                String::new(),
                "in String, required=true".to_string()
            ),
        ]
    );
    // the service's own parameters are not the entity's fields
    let own: Vec<String> = index
        .children("service:c.RowServices.take#Row")
        .into_iter()
        .filter(|artifact| artifact.kind == "parameter")
        .map(|artifact| artifact.short_name)
        .collect();
    assert_eq!(own.len(), 2, "{own:?}");
}

#[test]
fn auto_fields_and_extends_give_a_form_its_fields_and_bindings() {
    let mut index = index_of(&base_files());
    let own = String::new;
    let of = |origin: &str| origin.to_string();
    assert_eq!(
        fields(&index, "ByEntity"),
        [
            ("comments".to_string(), of("auto-fields-entity")),
            ("exampleId".to_string(), of("auto-fields-entity")),
            ("name".to_string(), own()),
        ]
    );
    assert_eq!(
        fields(&index, "ByService"),
        ["comments", "extra", "infoName", "kind", "name", "statusId"]
            .map(|name| (name.to_string(), of("auto-fields-service")))
    );
    assert_eq!(
        fields(&index, "Extended"),
        ["comments", "exampleId", "name"].map(|name| (name.to_string(), of("extends")))
    );
    // a form-list leaves out the very long text
    assert_eq!(
        fields(&index, "Listed"),
        ["exampleId", "name", "statusId"].map(|name| (name.to_string(), of("auto-fields-entity")))
    );
    // the expanded fields flow into the transition's service
    let bound: Vec<String> = index
        .bindings_of(&format!("form:{SCREEN_LOCATION}#ByService"), "")
        .into_iter()
        .map(|entry| entry.binding.to_id)
        .collect();
    assert!(
        bound.contains(&"parameter:service:c.ThingServices.create#Thing@in.infoName".to_string()),
        "{bound:?}"
    );

    // an entity field added: the services and forms that read the entity have it, in their own files
    read_into(
        &mut index,
        ArtifactKind::Entity,
        "component://c/entity/Entities.xml",
        &ENTITIES.replace("</entity>", r#"<field name="color" type="id"/></entity>"#),
    );
    index.resolve_all(&|_| false);
    assert!(index
        .describe("parameter:service:c.ThingServices.create#Thing@in.color")
        .is_some());
    assert!(fields(&index, "ByService").iter().any(|(name, _)| name == "color"));
    assert!(fields(&index, "Extended").iter().any(|(name, _)| name == "color"));
}

#[test]
fn a_path_form_binds_to_each_service_of_the_transition_by_its_field_maps() {
    let tasks = "component://c/screen/App/Tasks.xml";
    let save = r#"<screen>
    <transition name="save" method="get"><default-response url="."/></transition>
    <transition name="save" method="post">
        <service-call name="a.TaskServices.save#Task"><field-map field-name="name" from="taskName"/></service-call>
        <actions><service-call name="a.TaskServices.log#Task" in-map="true"/></actions>
        <default-response url="."/></transition>
</screen>"#;
    let mut index = index_of(&[
        (ArtifactKind::Screen, "component://c/screen/App.xml", "<screen/>"),
        (
            ArtifactKind::Screen,
            "component://c/screen/App/Order.xml",
            r#"<screen><widgets><form-single name="Find" transition="../Tasks/save">
                <field name="taskName"><default-field><text-line/></default-field></field></form-single></widgets></screen>"#,
        ),
        (ArtifactKind::Screen, tasks, save),
    ]);
    let bound = |index: &MemoryIndex| -> Vec<(String, String)> {
        index
            .bindings_of("form:component://c/screen/App/Order.xml#Find", "")
            .into_iter()
            .map(|entry| {
                let slot = entry.binding.to_path.unwrap_or_default();
                (entry.binding.to_id, slot.rsplit_once('#').unwrap().1.to_string())
            })
            .collect()
    };
    // the post transition's: the field-map renames the field into the first, the second takes the request
    assert_eq!(
        bound(&index),
        [
            (
                "parameter:service:a.TaskServices.save#Task@in.name".to_string(),
                "0".to_string()
            ),
            (
                "parameter:service:a.TaskServices.log#Task@in.taskName".to_string(),
                "1".to_string()
            ),
        ]
    );
    // the second call gone: one binding again
    read_into(
        &mut index,
        ArtifactKind::Screen,
        tasks,
        &save.replace(r#"<service-call name="a.TaskServices.log#Task" in-map="true"/>"#, ""),
    );
    index.resolve_all(&|_| false);
    assert_eq!(
        bound(&index),
        [(
            "parameter:service:a.TaskServices.save#Task@in.name".to_string(),
            "0".to_string()
        )]
    );
}

#[test]
fn a_required_in_parameter_no_field_gives_is_a_warning_on_the_form() {
    let location = "component://c/screen/Jobs.xml";
    let index = index_of(&[
        (
            ArtifactKind::Service,
            "component://c/service/c/JobServices.xml",
            r#"<services><service verb="run" noun="Job"><in-parameters>
                <parameter name="jobName" required="true"/><parameter name="level" required="true" default-value="1"/>
            </in-parameters></service></services>"#,
        ),
        (
            ArtifactKind::Screen,
            location,
            r#"<screen>
    <transition name="run"><service-call name="c.JobServices.run#Job"/><default-response url="."/></transition>
    <transition name="mapped"><service-call name="c.JobServices.run#Job"><field-map field-name="jobName" from="label"/></service-call>
        <default-response url="."/></transition>
    <widgets>
        <form-single name="Given" transition="run"><field name="jobName"><default-field><text-line/></default-field></field></form-single>
        <form-single name="Missing" transition="run"><field name="other"><default-field><text-line/></default-field></field></form-single>
        <form-single name="ByMap" transition="mapped"><field name="label"><default-field><text-line/></default-field></field></form-single>
        <form-single name="Hidden" transition="run"><hidden-parameters parameter-map="[jobName:name, x:1]"/></form-single>
        <form-single name="Through" transition="run" pass-through-parameters="true"/>
        <form-list name="Jobs" list="jobs"><row-selection id-field="jobName">
            <action><form-single name="Selected" transition="run"/></action></row-selection></form-list>
    </widgets>
</screen>"#,
        ),
    ]);
    let problems = crate::check::required_problems(&index);
    let forms: Vec<&str> = problems
        .iter()
        .map(|problem| problem.message.split(' ').nth(1).unwrap_or_default())
        .collect();
    assert_eq!(forms, ["Missing"], "{problems:?}");
    assert_eq!(problems[0].severity, crate::Severity::Warning);
    assert_eq!(problems[0].rule, "reference.required");
    assert!(
        problems[0].message.contains("jobName") && !problems[0].message.contains("level"),
        "{}",
        problems[0].message
    );
}

/// The bindings of a form, by the parameter each reaches.
fn bound_of(index: &MemoryIndex, form: &str) -> Vec<String> {
    let mut ids: Vec<String> = index
        .bindings_of(&format!("form:{SCREEN_LOCATION}#{form}"), "")
        .into_iter()
        .map(|entry| entry.binding.to_id)
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

#[test]
fn a_declared_field_with_no_widget_keeps_the_binding_of_the_field_it_merges_into() {
    let screen = SCREEN.replace(
        "</widgets>",
        r#"<form-single name="Header" extends="ByEntity" transition="save">
            <field name="exampleId"><header-field><text-find/></header-field></field></form-single>
        <form-single name="Titled" extends="ByEntity" transition="save">
            <field name="exampleId"><default-field title="Example"/></field></form-single>
        <form-single name="Button" extends="ByEntity" transition="save">
            <field name="exampleId"><default-field><submit/></default-field></field></form-single>
    </widgets>"#,
    );
    let mut files = base_files();
    files[2].2 = &screen;
    let index = index_of(&files);
    let example = "parameter:service:c.ThingServices.create#Thing@in.exampleId".to_string();
    // a header-field only: the inherited widget stays, and its binding; a submit of its own: none
    assert!(
        bound_of(&index, "Header").contains(&example),
        "{:?}",
        bound_of(&index, "Header")
    );
    assert!(
        !bound_of(&index, "Button").contains(&example),
        "{:?}",
        bound_of(&index, "Button")
    );
    // an empty default-field only sets the title: the inherited widget stays too
    assert!(
        bound_of(&index, "Titled").contains(&example),
        "{:?}",
        bound_of(&index, "Titled")
    );
    // declared, so no expanded field of its name
    assert!(fields(&index, "Header").contains(&("exampleId".to_string(), String::new())));
}

#[test]
fn parameters_merge_by_what_each_sets_as_moqui_merges_them() {
    let services = r#"<services>
    <service verb="define" noun="Example" type="interface">
        <in-parameters><auto-parameters include="pk"/><parameter name="mode" required="true"/>
            <parameter name="hidden" required="disabled"/><parameter name="size" type="Long"/></in-parameters>
    </service>
    <service verb="update" noun="Example">
        <implements service="c.ShapeServices.define#Example"/>
        <in-parameters><parameter name="mode"/><auto-parameters entity-name="c.Example" include="nonpk" required="true"/>
            <parameter name="size" required="true"/></in-parameters>
    </service>
</services>"#;
    let index = index_of(&[
        (ArtifactKind::Entity, "component://c/entity/Entities.xml", ENTITIES),
        (
            ArtifactKind::Service,
            "component://c/service/c/ShapeServices.xml",
            services,
        ),
    ]);
    let summary = |name: &str| {
        index
            .describe(&format!("parameter:service:c.ShapeServices.update#Example@in.{name}"))
            .map(|row| (row.origin, row.summary))
    };
    // the interface's auto-parameters read its own noun, the entity, as Java expands them there
    assert_eq!(
        summary("exampleId"),
        Some(("implements".to_string(), "in id, required=false".to_string()))
    );
    // a declared parameter that sets nothing keeps the implemented one's required, and its row says so
    assert_eq!(
        summary("mode"),
        Some((String::new(), "in String, required=true".to_string()))
    );
    // one that sets required keeps the implemented type
    assert_eq!(
        summary("size"),
        Some((String::new(), "in Long, required=true".to_string()))
    );
    // an auto field sets its type and required
    assert_eq!(
        summary("name"),
        Some((
            "auto-parameters".to_string(),
            "in text-medium, required=true".to_string()
        ))
    );
    // a disabled one is none
    assert_eq!(summary("hidden"), None);
}

#[test]
fn auto_fields_take_only_the_includes_moqui_takes() {
    let screen = r#"<screen><widgets>
        <form-single name="Odd"><auto-fields-entity entity-name="c.Example" include="some"/></form-single>
        <form-list name="Auto" list="xs"><auto-fields-service service-name="create#c.Example"/></form-list>
    </widgets></screen>"#;
    let index = index_of(&[
        (ArtifactKind::Entity, "component://c/entity/Entities.xml", ENTITIES),
        (ArtifactKind::Screen, SCREEN_LOCATION, screen),
    ]);
    assert!(fields(&index, "Odd").is_empty());
    // an entity-auto name: the noun's fields, a form-list's without the very long text
    let names: Vec<String> = fields(&index, "Auto").into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["exampleId", "name", "statusId"]);
}

#[test]
fn a_form_extending_a_form_has_the_fields_a_screen_extend_adds_to_it() {
    let extend = "component://site/screen-extend/c/screen/Things.xml";
    let screen = r#"<screen><widgets>
        <form-single name="Base"><field name="a"><default-field><text-line/></default-field></field></form-single>
        <form-single name="Child" extends="Base"/>
    </widgets></screen>"#;
    let index = index_of(&[
        (ArtifactKind::Screen, SCREEN_LOCATION, screen),
        (
            ArtifactKind::ScreenExtend,
            extend,
            r#"<screen-extend><form-single name="Base"><field name="b"><default-field><text-line/></default-field></field></form-single></screen-extend>"#,
        ),
    ]);
    assert_eq!(
        fields(&index, "Child"),
        [
            ("a".to_string(), "extends".to_string()),
            ("b".to_string(), "extends".to_string())
        ]
    );
}

#[test]
fn of_a_service_defined_twice_the_expansion_follows_one_definition_and_falls_back() {
    let one = "component://c/service/c/ThingServices.xml";
    let override_text = SERVICES.replace(r#"include="nonpk""#, r#"include="pk""#);
    let mut index = index_of(&base_files());
    read_into(
        &mut index,
        ArtifactKind::Service,
        "component://site/service/c/ThingServices.xml",
        &override_text,
    );
    index.resolve_all(&|_| false);
    let path = |index: &MemoryIndex| {
        index
            .describe("parameter:service:c.ThingServices.create#Thing@in.infoName")
            .map(|row| row.path)
    };
    // the file that sorts last, whatever order they were read in: the site's, with its own auto-parameters
    assert_eq!(
        path(&index),
        Some(path_of("component://site/service/c/ThingServices.xml"))
    );
    assert!(index
        .describe("parameter:service:c.ThingServices.create#Thing@in.exampleId")
        .is_some());
    // the override gone: the other definition's
    let site = path_of("component://site/service/c/ThingServices.xml");
    index.artifacts.retain(|artifact| artifact.path != site);
    index.refs.retain(|(file, _)| *file != site);
    index.bindings.retain(|(file, _)| *file != site);
    index.resolve_all(&|_| false);
    assert_eq!(path(&index), Some(path_of(one)));
    assert!(index
        .describe("parameter:service:c.ThingServices.create#Thing@in.exampleId")
        .is_none());
}

#[test]
fn an_entity_read_again_keeps_its_fields_order_before_its_extensions() {
    let extend = r#"<entities><extend-entity entity-name="Example" package="c"><field name="added" type="id"/></extend-entity></entities>"#;
    let mut index = index_of(&[
        (ArtifactKind::Entity, "component://c/entity/Entities.xml", ENTITIES),
        (ArtifactKind::Entity, "component://site/entity/SiteEntities.xml", extend),
        (
            ArtifactKind::Service,
            "component://c/service/c/ThingServices.xml",
            SERVICES,
        ),
    ]);
    let order = |index: &MemoryIndex| -> Vec<String> {
        index
            .artifacts
            .iter()
            .filter(|row| row.origin == "auto-parameters")
            .map(|row| row.short_name.clone())
            .collect()
    };
    let before = order(&index);
    assert_eq!(before.last().map(String::as_str), Some("added"), "{before:?}");
    read_into(
        &mut index,
        ArtifactKind::Entity,
        "component://c/entity/Entities.xml",
        ENTITIES,
    );
    index.resolve_all(&|_| false);
    assert_eq!(order(&index), before);
}

#[test]
fn a_link_reaches_a_get_transition_and_a_form_a_post_one() {
    let index = index_of(&[
        (ArtifactKind::Screen, "component://c/screen/App.xml", "<screen/>"),
        (
            ArtifactKind::Screen,
            "component://c/screen/App/Tasks.xml",
            r#"<screen><transition name="go" method="get"><default-response url="."/></transition>
                <transition name="go" method="post"><default-response url="."/></transition></screen>"#,
        ),
        (
            ArtifactKind::Screen,
            "component://c/screen/App/Order.xml",
            r#"<screen><widgets><link url="../Tasks/go" text="Go"/>
                <form-single name="Post" transition="../Tasks/go"><field name="a"><default-field><text-line/></default-field></field></form-single></widgets></screen>"#,
        ),
    ]);
    let targets: Vec<(&str, Option<&str>)> = index
        .refs
        .iter()
        .map(|(_, row)| row)
        .filter(|row| row.to_kind == ToKind::ScreenPath)
        .map(|row| (row.ref_type.as_str(), row.to_id.as_deref()))
        .collect();
    let tasks = "transition:component://c/screen/App/Tasks.xml#go";
    assert_eq!(
        targets,
        [
            ("link", Some(format!("{tasks}:get").as_str())),
            ("form", Some(format!("{tasks}:post").as_str()))
        ]
    );
}

#[test]
fn a_reader_of_an_entity_by_its_short_name_is_found_after_the_entity_is_gone() {
    let services = r#"<services>
    <service verb="save" noun="Example"><in-parameters><auto-parameters entity-name="Example"/></in-parameters></service>
    <service verb="make" noun="Example"><implements service="create#Example"/></service>
</services>"#;
    let entity = extract(
        &FileInfo {
            path: "/tmp/derive/e.xml",
            location: "component://c/entity/Entities.xml",
            component: "c",
            kind: ArtifactKind::Entity,
        },
        ENTITIES,
    )
    .unwrap();
    let service = extract(
        &FileInfo {
            path: "/tmp/derive/s.xml",
            location: "component://c/service/c/ExampleServices.xml",
            component: "c",
            kind: ArtifactKind::Service,
        },
        services,
    )
    .unwrap();
    let mut resolver = Resolver::default();
    for artifact in entity.artifacts.iter().chain(&service.artifacts) {
        resolver.add(artifact);
    }
    let readers = |resolver: &Resolver, id: &str| {
        let mut found: Vec<String> = resolver
            .dependents(&HashSet::from([id.to_string()]))
            .into_iter()
            .collect();
        found.sort();
        found
    };
    let both = [
        "service:c.ExampleServices.make#Example",
        "service:c.ExampleServices.save#Example",
    ];
    assert_eq!(readers(&resolver, "entity:c.Example"), both);
    for artifact in &entity.artifacts {
        resolver.remove(artifact);
    }
    // the update names it by its short name too (mod.rs `apply`)
    assert_eq!(readers(&resolver, "entity:Example"), both);
}

#[test]
fn a_directory_subscreen_named_like_a_transition_comes_before_it() {
    let order = "component://c/screen/App/Order.xml";
    let mut index = index_of(&[
        (ArtifactKind::Screen, "component://c/screen/App.xml", "<screen/>"),
        (
            ArtifactKind::Screen,
            order,
            r#"<screen>
    <transition name="ship"><service-call name="a.OrderServices.ship#Order"/><default-response url="."/></transition>
    <widgets><link url="ship" text="Ship"/>
        <form-single name="Ship" transition="ship"><field name="orderId"><default-field><text-line/></default-field></field></form-single>
    </widgets></screen>"#,
        ),
    ]);
    let reached = |index: &MemoryIndex| -> (Option<String>, Vec<String>) {
        let link = index
            .refs
            .iter()
            .map(|(_, row)| row)
            .find(|row| row.ref_type == "link")
            .and_then(|row| row.to_id.clone());
        let bound = index
            .bindings_of(&format!("form:{order}#Ship"), "")
            .into_iter()
            .map(|entry| entry.binding.to_id)
            .collect();
        (link, bound)
    };
    assert_eq!(
        reached(&index),
        (
            Some(format!("transition:{order}#ship:any")),
            vec!["parameter:service:a.OrderServices.ship#Order@in.orderId".to_string()]
        )
    );
    // a directory subscreen of the name: the link and the form reach it, as Moqui walks the path; no service takes the
    // field there, so its binding names its path
    read_into(
        &mut index,
        ArtifactKind::Screen,
        "component://c/screen/App/Order/ship.xml",
        "<screen/>",
    );
    index.resolve_all(&|_| false);
    assert_eq!(
        reached(&index),
        (
            Some("screen:component://c/screen/App/Order/ship.xml".to_string()),
            vec![format!("parameter:screen-path:{order}#ship@in.orderId")]
        )
    );
}

#[test]
fn a_same_screen_form_binds_by_the_transition_it_posts_to_and_a_link_through_a_wrapper() {
    let app = "component://c/screen/App.xml";
    let index = index_of(&[
        (
            ArtifactKind::Screen,
            app,
            r#"<screen><subscreens><subscreens-item name="Wrap" location="component://c/screen/Wrap.xml" no-sub-path="true"/></subscreens>
    <transition name="ship"><default-response url="."/></transition>
    <transition name="save" method="get"><service-call name="a.S.view#Thing"/><default-response url="."/></transition>
    <transition name="save" method="post"><service-call name="a.S.save#Thing" in-map="[a:1]"/><default-response url="."/></transition>
    <widgets><link url="ship" text="Ship"/>
        <form-single name="Save" transition="save"><field name="thingId"><default-field><text-line/></default-field></field></form-single>
    </widgets></screen>"#,
        ),
        (ArtifactKind::Screen, "component://c/screen/Wrap.xml", "<screen/>"),
        (ArtifactKind::Screen, "component://c/screen/Wrap/ship.xml", "<screen/>"),
    ]);
    // the link goes through the no-sub-path item that holds a child of its name, as the walk does
    let link = index
        .refs
        .iter()
        .map(|(_, row)| row)
        .find(|row| row.ref_type == "link")
        .and_then(|row| row.to_id.clone());
    assert_eq!(link.as_deref(), Some("screen:component://c/screen/Wrap/ship.xml"));
    // the form posts to the post transition, whose call takes none of the request: no binding, though the get one's
    // call would take it
    assert!(index.bindings_of(&format!("form:{app}#Save"), "").is_empty());
}

/// The fields of the entity `id` with each one's origin (empty: declared) and summary, in name order.
fn entity_fields(index: &MemoryIndex, id: &str) -> Vec<(String, String, String)> {
    let mut found: Vec<(String, String, String)> = index
        .children(id)
        .into_iter()
        .filter(|artifact| artifact.kind == "field")
        .map(|artifact| (artifact.short_name, artifact.origin, artifact.summary))
        .collect();
    found.sort();
    found
}

const VIEW_ENTITIES: &str = r#"<entities>
    <entity entity-name="Status" package="c">
        <field name="statusId" type="id" is-pk="true"/><field name="description" type="text-medium"/>
    </entity>
    <view-entity entity-name="ExampleAndStatus" package="c">
        <member-entity entity-alias="EX" entity-name="c.Example"/>
        <member-entity entity-alias="ST" entity-name="Status" join-from-alias="EX"><key-map field-name="statusId"/></member-entity>
        <alias-all entity-alias="EX"><exclude field="comments"/></alias-all>
        <alias-all entity-alias="ST" prefix="status"/>
        <alias entity-alias="ST" name="statusLabel" field="description"/>
        <alias entity-alias="EX" name="name" type="text-long"/>
        <alias name="total" type="number-decimal"><complex-alias operator="+"><complex-alias-field entity-alias="EX" field="exampleId"/></complex-alias></alias>
    </view-entity>
</entities>"#;

/// `custom-fields="true"` is a field of the entity, on an `extend-entity` too. An `alias-all`, an `auto-parameters` and an
/// `auto-fields-entity` leave it out; an alias of one of its keys comes from it.
#[test]
fn the_custom_fields_of_an_entity_are_a_field_that_is_not_taken_by_itself() {
    let entities = r#"<entities>
    <entity entity-name="Bag" package="c" custom-fields="true"><field name="bagId" type="id" is-pk="true"/></entity>
    <extend-entity entity-name="Example" package="c" custom-fields="true"/>
    <view-entity entity-name="BagView" package="c">
        <member-entity entity-alias="BAG" entity-name="c.Bag"/><alias-all entity-alias="BAG"/>
        <alias entity-alias="BAG" name="severity" field="customFields.severity"/>
    </view-entity>
</entities>"#;
    let services = r#"<services><service verb="take" noun="Bag"><in-parameters><auto-parameters entity-name="c.Bag"/>
        </in-parameters></service></services>"#;
    let screen = r#"<screen><widgets><form-single name="BagForm"><auto-fields-entity entity-name="c.Bag"/></form-single>
        </widgets></screen>"#;
    let mut files = base_files();
    files.push((ArtifactKind::Entity, "component://c/entity/Bags.xml", entities));
    files.push((
        ArtifactKind::Service,
        "component://c/service/c/BagServices.xml",
        services,
    ));
    files.push((ArtifactKind::Screen, "component://c/screen/Bags.xml", screen));
    let index = index_of(&files);
    let names = |parent: &str| -> Vec<String> {
        let mut names: Vec<String> = index
            .children(parent)
            .into_iter()
            .filter(|artifact| matches!(artifact.kind.as_str(), "field" | "parameter" | "form-field"))
            .map(|artifact| artifact.short_name)
            .collect();
        names.sort();
        names
    };
    assert_eq!(names("entity:c.Bag"), ["bagId", "customFields"]);
    assert!(names("entity:c.Example").contains(&"customFields".to_string()));
    assert_eq!(names("entity:c.BagView"), ["bagId", "severity"]);
    assert_eq!(names("service:c.BagServices.take#Bag"), ["bagId"]);
    assert_eq!(names("form:component://c/screen/Bags.xml#BagForm"), ["bagId"]);
}

/// A view entity's `alias-all` gives it a field for each member field, its prefix before the field's name and the names
/// its aliases have left out, as Moqui completes the view; each alias has the key and type of the member field it reads,
/// its own type winning; and a service's `auto-parameters` of the view takes them all. A member entity's new field
/// reaches the view, and through it the service.
#[test]
fn a_view_entity_has_its_alias_all_fields_and_the_key_and_type_of_each_alias() {
    let services = r#"<services>
    <service verb="find" noun="ExampleAndStatus">
        <in-parameters><auto-parameters entity-name="c.ExampleAndStatus" include="pk"/></in-parameters>
    </service>
</services>"#;
    let mut files = base_files();
    files.push((
        ArtifactKind::Entity,
        "component://c/entity/ViewEntities.xml",
        VIEW_ENTITIES,
    ));
    files.push((
        ArtifactKind::Service,
        "component://c/service/c/ViewServices.xml",
        services,
    ));
    let mut index = index_of(&files);
    let view = "entity:c.ExampleAndStatus";
    let field = |name: &str, origin: &str, summary: &str| (name.to_string(), origin.to_string(), summary.to_string());
    assert_eq!(
        entity_fields(&index, view),
        [
            // the excluded field and the one an alias names are not aliased again
            field("exampleId", "alias-all", "id, pk"),
            field("name", "", "text-long"),
            field("statusDescription", "alias-all", "text-medium"),
            field("statusId", "alias-all", "id"),
            field("statusLabel", "", "text-medium"),
            field("statusStatusId", "alias-all", "id, pk"),
            field("total", "", "number-decimal"),
        ]
    );
    // an alias-all's field is in the view's file
    let example_id = index.describe("field:c.ExampleAndStatus.exampleId").unwrap();
    assert_eq!(example_id.path, path_of("component://c/entity/ViewEntities.xml"));
    let pk_params = |index: &MemoryIndex| -> Vec<String> {
        let mut names: Vec<String> = index
            .children("service:c.ViewServices.find#ExampleAndStatus")
            .into_iter()
            .filter(|artifact| artifact.kind == "parameter")
            .map(|artifact| artifact.short_name)
            .collect();
        names.sort();
        names
    };
    assert_eq!(pk_params(&index), ["exampleId", "statusStatusId"]);

    // a key field added to a member: an alias of the view, and a parameter of the service that reads the view
    read_into(
        &mut index,
        ArtifactKind::Entity,
        "component://c/entity/Entities.xml",
        &ENTITIES.replace(
            r#"<field name="name""#,
            r#"<field name="seqId" type="id" is-pk="true"/><field name="name""#,
        ),
    );
    index.resolve_all(&|_| false);
    assert!(index.describe("field:c.ExampleAndStatus.seqId").is_some());
    assert_eq!(pk_params(&index), ["exampleId", "seqId", "statusStatusId"]);
}

/// A parameter written before an `auto-parameters` of its name takes the field's type and `required`, as Moqui merges
/// the fields into what is written before; one written after sets what it gives over the field.
#[test]
fn a_parameter_before_its_auto_parameters_takes_the_fields_type_and_required() {
    let services = r#"<services>
    <service verb="update" noun="Example">
        <in-parameters><parameter name="statusId" type="Long" required="true"/>
            <auto-parameters entity-name="c.Example" include="nonpk"/><parameter name="name" required="true"/></in-parameters>
    </service>
</services>"#;
    let index = index_of(&[
        (ArtifactKind::Entity, "component://c/entity/Entities.xml", ENTITIES),
        (
            ArtifactKind::Service,
            "component://c/service/c/OrderServices.xml",
            services,
        ),
    ]);
    let summary = |name: &str| {
        index
            .describe(&format!("parameter:service:c.OrderServices.update#Example@in.{name}"))
            .map(|row| (row.origin, row.summary))
    };
    assert_eq!(
        summary("statusId"),
        Some((String::new(), "in id, required=false".to_string()))
    );
    assert_eq!(
        summary("name"),
        Some((String::new(), "in text-medium, required=true".to_string()))
    );
    assert_eq!(
        summary("comments"),
        Some((
            "auto-parameters".to_string(),
            "in text-very-long, required=false".to_string()
        ))
    );
}

/// A REST method's service gives the method its parameters, as a transition's own `service-call` does (the path
/// parameters its own), and each path parameter the service takes is bound into it.
#[test]
fn a_rest_method_takes_its_services_parameters_and_binds_its_path_into_them() {
    let services = r#"<services>
    <service verb="store" noun="Example">
        <in-parameters><auto-parameters entity-name="c.Example"/></in-parameters>
        <out-parameters><parameter name="done" type="Boolean"/></out-parameters>
    </service>
</services>"#;
    let rest = r#"<resource name="things">
    <id name="exampleId"><method type="put"><service name="c.StoreServices.store#Example"/></method></id>
</resource>"#;
    let index = index_of(&[
        (ArtifactKind::Entity, "component://c/entity/Entities.xml", ENTITIES),
        (
            ArtifactKind::Service,
            "component://c/service/c/StoreServices.xml",
            services,
        ),
        (ArtifactKind::Rest, "component://c/service/c.rest.xml", rest),
    ]);
    let method = "rest:/things/{exampleId}:put";
    let mut params: Vec<(String, String)> = index
        .children(method)
        .into_iter()
        .filter(|artifact| artifact.kind == "parameter")
        .map(|artifact| (artifact.id.rsplit_once('@').unwrap().1.to_string(), artifact.origin))
        .collect();
    params.sort();
    let param = |name: &str, origin: &str| (name.to_string(), origin.to_string());
    assert_eq!(
        params,
        [
            param("in.comments", "service-call"),
            param("in.name", "service-call"),
            param("in.statusId", "service-call"),
            param("out.done", "service-call"),
            param("path.exampleId", ""),
        ]
    );
    let bound: Vec<(String, Option<String>)> = index
        .bindings_of(method, "")
        .into_iter()
        .map(|entry| (entry.binding.to_id, entry.binding.source_id))
        .collect();
    assert_eq!(
        bound,
        [(
            "parameter:service:c.StoreServices.store#Example@in.exampleId".to_string(),
            Some(format!("parameter:{method}@path.exampleId"))
        )]
    );
}

/// What takes an entity field's name from it, for a rename: the parameters of the `auto-parameters` that read its
/// entity, the fields of the forms that read the entity or those services, a declared field of that name merging with
/// one, and an alias-all's alias; and what reads it by another name stops it (a view alias's `field`, a prefixed
/// alias-all).
#[test]
fn an_entity_fields_name_family_follows_what_takes_its_name() {
    let mut files = base_files();
    files.push((
        ArtifactKind::Entity,
        "component://c/entity/ViewEntities.xml",
        VIEW_ENTITIES,
    ));
    let index = index_of(&files);
    let family = index.name_family("field:c.Example.statusId");
    let screen = SCREEN_LOCATION;
    for id in [
        "field:c.Example.statusId".to_string(),
        "parameter:service:c.ThingServices.create#Thing@in.statusId".to_string(),
        format!("form-field:{screen}#ByService@statusId"),
        format!("form-field:{screen}#Listed@statusId"),
        "field:c.ExampleAndStatus.statusId".to_string(),
    ] {
        assert!(family.ids.contains(&id), "{id} in {:?}", family.ids);
    }
    // the excluded field of a form is none of it, and its exclude is edited with it
    assert!(!family.ids.contains(&format!("form-field:{screen}#ByEntity@statusId")));
    assert_eq!(family.blocking, Vec::<String>::new());
    assert_eq!(
        family.edits,
        [resolve::NameEdit {
            artifact: format!("form:{screen}#ByEntity"),
            attribute: "field-name".to_string(),
            exclude_of: Some(resolve::ExcludeOf {
                element: "auto-fields-entity".to_string(),
                key_attribute: "entity-name".to_string(),
                key: Some("c.Example".to_string()),
            }),
        }]
    );
    // a field a view alias names in its field is edited there; a prefixed alias-all's stops it
    let status = index.name_family("field:c.Status.description");
    assert_eq!(
        status.blocking,
        ["c.ExampleAndStatus aliases it as statusDescription by a prefixed alias-all"]
    );
    assert_eq!(
        status.edits,
        [resolve::NameEdit {
            artifact: "field:c.ExampleAndStatus.statusLabel".to_string(),
            attribute: "field".to_string(),
            exclude_of: None,
        }]
    );
}

/// A rename follows what a row was made from, not its name: a view's alias of another member's field of that name, a
/// parameter an `include="pk"` leaves apart from a non-key field, and a declared field an `auto-fields-entity` excludes
/// the field from are none of the family. A `member-relationship`'s member is the relationship's related entity.
#[test]
fn a_name_family_follows_provenance_not_names() {
    let entities = r#"<entities>
    <entity entity-name="Order" package="c">
        <field name="orderId" type="id" is-pk="true"/><field name="statusId" type="id"/>
        <relationship type="one" related="c.Status"/>
    </entity>
    <entity entity-name="Status" package="c"><field name="statusId" type="id" is-pk="true"/><field name="label" type="text-medium"/></entity>
    <view-entity entity-name="OrderStatus" package="c">
        <member-entity entity-alias="O" entity-name="c.Order"/>
        <member-relationship entity-alias="S" join-from-alias="O" relationship="c.Status"/>
        <alias-all entity-alias="S"/>
    </view-entity>
</entities>"#;
    let services = r#"<services>
    <service verb="find" noun="Order">
        <in-parameters><auto-parameters entity-name="c.Order" include="pk"/><parameter name="statusId"/></in-parameters>
    </service>
</services>"#;
    let screen = r#"<screen><widgets><form-single name="Edit">
        <auto-fields-entity entity-name="c.Order"><exclude field-name="statusId"/></auto-fields-entity>
        <field name="statusId"><default-field><text-line/></default-field></field>
    </form-single></widgets></screen>"#;
    let index = index_of(&[
        (ArtifactKind::Entity, "component://c/entity/Order.xml", entities),
        (
            ArtifactKind::Service,
            "component://c/service/c/OrderServices.xml",
            services,
        ),
        (ArtifactKind::Screen, "component://c/screen/Order.xml", screen),
    ]);
    // the view's statusId is the related Status's, by the member-relationship
    let view_status = index.describe("field:c.OrderStatus.statusId").expect("aliased");
    assert_eq!(view_status.summary, "id, pk");
    let family = index.name_family("field:c.Order.statusId");
    assert_eq!(family.ids, ["field:c.Order.statusId"]);
    assert_eq!(family.blocking, Vec::<String>::new());
    // the form's exclude names it, and is edited with it
    assert_eq!(family.edits.len(), 1, "{:?}", family.edits);
    let status = index.name_family("field:c.Status.statusId");
    assert!(
        status.ids.contains(&"field:c.OrderStatus.statusId".to_string()),
        "{:?}",
        status.ids
    );
}

/// A parameter declared both before and after an auto-parameters merges twice, as the runtime merges it: the field
/// sets its type over the first, the second sets its required over that. An implemented service's auto-parameters with
/// no entity-name read that service's own noun, not the implementing one's.
#[test]
fn a_parameter_declared_twice_merges_twice_and_an_implemented_auto_reads_its_noun() {
    let services = r#"<services>
    <service verb="update" noun="Example">
        <in-parameters><parameter name="name" type="Long"/><auto-parameters entity-name="c.Example" include="nonpk"/>
            <parameter name="name" required="true"/></in-parameters>
    </service>
    <service verb="define" noun="Nothing" type="interface"><in-parameters><auto-parameters include="pk"/></in-parameters></service>
    <service verb="create" noun="Example"><implements service="c.TwiceServices.define#Nothing"/></service>
</services>"#;
    let index = index_of(&[
        (ArtifactKind::Entity, "component://c/entity/Entities.xml", ENTITIES),
        (
            ArtifactKind::Service,
            "component://c/service/c/TwiceServices.xml",
            services,
        ),
    ]);
    let summary = |id: &str| index.describe(id).map(|row| row.summary);
    assert_eq!(
        summary("parameter:service:c.TwiceServices.update#Example@in.name").as_deref(),
        Some("in text-medium, required=true")
    );
    // define#Nothing's noun is no entity: no exampleId though the implementing service's noun is Example
    assert_eq!(
        summary("parameter:service:c.TwiceServices.create#Example@in.exampleId"),
        None
    );
}

/// Of two implemented services, the second's parameter of a name the first gives only by its auto-parameters merges
/// into the field, as the runtime keeps the first's as its auto element; a reverse relationship is found by its source
/// entity's full name, or a short name only one source entity has.
#[test]
fn a_second_implemented_parameter_merges_into_the_firsts_auto_field() {
    let services = r#"<services>
    <service verb="define" noun="Auto" type="interface"><in-parameters><auto-parameters entity-name="c.Example" include="nonpk"/></in-parameters></service>
    <service verb="define" noun="Named" type="interface"><in-parameters><parameter name="name" type="Long"/></in-parameters></service>
    <service verb="save" noun="Both">
        <implements service="c.PairServices.define#Auto"/><implements service="c.PairServices.define#Named"/>
    </service>
</services>"#;
    let entities = r#"<entities>
    <entity entity-name="Status" package="c"><field name="statusId" type="id" is-pk="true"/></entity>
    <entity entity-name="Order" package="a"><field name="orderId" type="id" is-pk="true"/><field name="statusId" type="id"/>
        <relationship type="one" related="c.Status"/></entity>
    <entity entity-name="Order" package="b"><field name="orderId" type="id" is-pk="true"/><field name="statusId" type="id"/>
        <relationship type="one" related="c.Status"/></entity>
    <view-entity entity-name="ByShort" package="c">
        <member-entity entity-alias="S" entity-name="c.Status"/>
        <member-relationship entity-alias="O" join-from-alias="S" relationship="Order"/><alias entity-alias="O" name="orderId"/>
    </view-entity>
    <view-entity entity-name="ByFull" package="c">
        <member-entity entity-alias="S" entity-name="c.Status"/>
        <member-relationship entity-alias="O" join-from-alias="S" relationship="b.Order"/><alias entity-alias="O" name="orderId"/>
    </view-entity>
</entities>"#;
    let index = index_of(&[
        (ArtifactKind::Entity, "component://c/entity/Entities.xml", ENTITIES),
        (ArtifactKind::Entity, "component://c/entity/Orders.xml", entities),
        (
            ArtifactKind::Service,
            "component://c/service/c/PairServices.xml",
            services,
        ),
    ]);
    let summary = |id: &str| index.describe(id).map(|row| row.summary);
    assert_eq!(
        summary("parameter:service:c.PairServices.save#Both@in.name").as_deref(),
        Some("in Long, required=false")
    );
    // two source entities named Order: the short name is no one's
    assert_eq!(summary("field:c.ByShort.orderId").as_deref(), Some(""));
    assert_eq!(summary("field:c.ByFull.orderId").as_deref(), Some("id, pk"));
}

/// A view's member-relationship by the related entity's short name, and by an auto-reverse relationship moqui-db adds
/// to the related entity for another's relationship to it.
#[test]
fn a_member_relationship_by_short_name_and_by_an_auto_reverse_relationship() {
    let entities = r#"<entities>
    <entity entity-name="Order" package="c"><field name="orderId" type="id" is-pk="true"/><field name="statusId" type="id"/>
        <relationship type="one" related="c.Status"/></entity>
    <entity entity-name="Status" package="c"><field name="statusId" type="id" is-pk="true"/><field name="label" type="text-medium"/></entity>
    <view-entity entity-name="OrderLabel" package="c">
        <member-entity entity-alias="O" entity-name="c.Order"/>
        <member-relationship entity-alias="S" join-from-alias="O" relationship="Status"/>
        <alias entity-alias="S" name="label"/>
    </view-entity>
    <view-entity entity-name="StatusOrder" package="c">
        <member-entity entity-alias="S" entity-name="c.Status"/>
        <member-relationship entity-alias="O" join-from-alias="S" relationship="Order"/>
        <alias entity-alias="O" name="orderId"/>
    </view-entity>
</entities>"#;
    let index = index_of(&[(ArtifactKind::Entity, "component://c/entity/Order.xml", entities)]);
    let summary = |id: &str| index.describe(id).map(|row| row.summary);
    assert_eq!(summary("field:c.OrderLabel.label").as_deref(), Some("text-medium"));
    assert_eq!(summary("field:c.StatusOrder.orderId").as_deref(), Some("id, pk"));
}
