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

//! Small merged fixtures exercise the decisions in plans/Data-Model-Review.md §2 and §7.

use super::*;
use crate::index::{extract::extract, FileInfo};
use crate::ArtifactKind;
use compatibility::{compare, snapshot, Snapshot};
use moqui_db::model::EntityModel;

const CONF: &str = r#"<database-list>
  <dictionary-type type="id" java-type="String" default-sql-type="VARCHAR(40)"/>
  <dictionary-type type="date-time" java-type="Timestamp" default-sql-type="TIMESTAMP"/>
  <dictionary-type type="text-medium" java-type="String" default-sql-type="VARCHAR(255)"/>
  <database name="postgres"/><database name="mysql"/><database name="mysql8"/>
</database-list>"#;
const BASE: &str = r#"<entity entity-name="Grant" package="app">
    <field name="actorId" type="id" is-pk="true"/>
    <field name="roleId" type="id" is-pk="true"/>
    <index name="ROLE_ACTOR"><index-field name="roleId"/><index-field name="actorId"/></index>
</entity>"#;

fn model(conf: &MNode, body: &str) -> EntityModel {
    let document = MNode::parse_text("model.xml", &format!("<entities>{body}</entities>")).unwrap();
    let model = EntityModel::load(conf, &[document]).unwrap();
    assert!(model.problems().is_empty(), "{:?}", model.problems());
    model
}

fn capture(settings: &str, xml: &str) -> Snapshot {
    let conf = MNode::parse_text("conf.xml", settings).unwrap();
    snapshot(
        &model(&conf, xml),
        BTreeSet::from(["application".into()]),
        &Dialects::load(&conf).unwrap(),
    )
    .unwrap()
}

#[test]
fn storage_changes_cannot_hide_behind_unchanged_names() {
    let old = capture(CONF, BASE);
    let extension =
        r#"<extend-entity entity-name="Grant" package="app"><field name="note" type="id"/></extend-entity>"#;
    let nullable = format!("{BASE}{extension}");
    assert!(compare(&old, &capture(CONF, &nullable)).errors.is_empty());
    for (changed, rule) in [
        (
            BASE.replacen("actorId", "placeholder", 1)
                .replacen("roleId", "actorId", 1)
                .replace("placeholder", "roleId"),
            "ordered primary key",
        ),
        (
            BASE.replace("name=\"ROLE_ACTOR\"", "name=\"ROLE_ACTOR\" unique=\"true\""),
            "changed index",
        ),
        (BASE.replace("<index-field name=\"actorId\"/>", ""), "changed index"),
        (
            BASE.replace("name=\"roleId\" type=", "name=\"roleId\" column-name=\"OTHER\" type="),
            "changed column",
        ),
        (
            nullable.replace("name=\"note\"", "name=\"note\" not-null=\"true\""),
            "new required column",
        ),
        (
            BASE.replace("package=\"app\"", "package=\"app\" table-name=\"NEW\""),
            "storage moved",
        ),
    ] {
        let errors = compare(&old, &capture(CONF, &changed)).errors;
        for dialect in ["postgres", "mysql8", "mysql"] {
            assert!(
                errors
                    .iter()
                    .any(|err| err.starts_with(&format!("{dialect} ")) && err.contains(rule)),
                "{errors:?}"
            );
        }
    }
    let mysql8 = CONF.replace(
        r#"<database name="mysql8"/>"#,
        r#"<database name="mysql8"><database-type type="id" sql-type="VARCHAR(32)"/></database>"#,
    );
    let errors = compare(&old, &capture(&mysql8, BASE)).errors;
    assert_eq!(errors.len(), 1);
    assert!(errors.first().unwrap().contains("mysql8 dictionary id"));
}

#[test]
fn old_parent_delete_must_still_work() {
    let child = r#"<entity entity-name="Child" package="app">
      <field name="actorId" type="id" is-pk="true"/>
      <field name="roleId" type="id"/>
      <relationship type="one" related="app.Grant"><key-map field-name="actorId"/><key-map field-name="roleId"/></relationship>
    </entity>"#;
    let old = capture(CONF, BASE);
    let new = format!("{BASE}{child}");
    assert_eq!(compare(&old, &capture(CONF, &new)).errors.len(), 3);
    let logical = capture(CONF, &new.replace("\"one\"", "\"one-nofk\""));
    assert!(compare(&old, &logical).errors.is_empty());
    assert_eq!(compare(&logical, &capture(CONF, &new)).errors.len(), 3);
}

#[test]
fn mixed_versions_share_runtime_and_in_place_rebuilds() {
    for mark in ["runtime", "rebuilt"] {
        let xml = BASE.replace("<entity ", &format!("<entity {mark}=\"true\" "));
        let old = capture(CONF, &xml);
        let changed = xml.replace("roleId", "grantId");
        assert!(!compare(&old, &capture(CONF, &changed)).errors.is_empty());
        let replacement = capture(CONF, &changed.replace("Grant", "NewGrant"));
        assert_eq!(compare(&old, &replacement).errors.is_empty(), mark == "rebuilt");
    }
    let fixture = BASE.replace("package=\"app\"", "package=\"moqui.test\"");
    assert!(compare(&capture(CONF, &fixture), &capture(CONF, BASE))
        .errors
        .is_empty());
}

#[test]
fn only_new_violations_fail_and_uncertain_findings_stay_advisory() {
    let conf = MNode::parse_text("conf.xml", CONF).unwrap();
    let xml = r#"<entity entity-name="Period" package="app" runtime="true">
        <field name="fromDate" type="date-time" is-pk="true"/>
        <field name="siteId" type="id"/>
        <field name="paramsJson" type="text-medium"/>
    </entity>"#;
    let index = MemoryIndex::default();
    let mut report = rules::lint(&model(&conf, xml), &index);
    assert!(report.review.contains("id-without-relationship app.Period.siteId"));
    report.check(&BTreeSet::from([
        "date-in-key app.Period.fromDate".into(),
        "retired".into(),
    ]));
    assert_eq!((report.known, report.retired), (1, 1));
    assert_eq!(
        report.errors,
        BTreeSet::from(["bounded-json app.Period.paramsJson".into()])
    );
    let rebuilt = rules::lint(&model(&conf, &xml.replace("runtime", "rebuilt")), &index);
    assert_eq!(rebuilt.errors, report.errors);
}

#[test]
fn a_lock_merged_into_a_named_lock_scope_keeps_its_fence_and_sim_protections_by_scope() {
    // the quota lock's rows are NamedLock rows of scope LlmQuota: the scope lists carry what the entity lists carried
    let mut report = Report::default();
    rules::check_scoped_inheritance(&mut report, "moqui.agent.AgentRun", "LlmQuota");
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    rules::check_scoped_inheritance(&mut report, "moqui.agent.AgentRun", "CallLimit");
    assert!(report
        .errors
        .contains("missing-fence-protection NamedLock:CallLimit from moqui.agent.AgentRun"));
    assert!(report
        .errors
        .contains("missing-sim-protection NamedLock:CallLimit from moqui.agent.AgentRun"));
}

#[test]
fn inherited_guards_and_cross_database_constraints() {
    let mut report = Report::default();
    rules::check_inheritance(&mut report, "moqui.agent.AgentRun", "app.Extracted");
    assert!(report.errors.iter().any(|key| key.starts_with("missing-fence")));
    assert!(report.errors.iter().any(|key| key.starts_with("missing-sim")));
    rules::check_inheritance(&mut report, "moqui.security.UserLoginKey", "app.Token");
    assert!(report.errors.iter().any(|key| key.starts_with("missing-identity")));
    assert!(report.errors.iter().any(|key| key.starts_with("missing-mesh")));
    let conf = MNode::parse_text("conf.xml", CONF).unwrap();
    let xml = r#"<entity entity-name="Asset" package="app" group="content">
      <field name="assetId" type="id" is-pk="true"/></entity>
      <entity entity-name="Link" package="app"><field name="assetId" type="id" is-pk="true"/>
      <relationship type="one" related="app.Asset"/></entity>"#;
    let index = MemoryIndex::default();
    let invalid = rules::lint(&model(&conf, xml), &index);
    assert!(invalid
        .errors
        .iter()
        .any(|key| key.starts_with("cross-content-foreign-key")));
    assert!(
        rules::lint(&model(&conf, &xml.replace("\"one\"", "\"one-nofk\"")), &index)
            .errors
            .is_empty()
    );
}

#[test]
fn a_new_index_using_a_deprecated_field_is_a_new_reference() {
    let conf = MNode::parse_text("conf.xml", CONF).unwrap();
    let xml = BASE.replace("name=\"roleId\" type=", "name=\"roleId\" deprecated=\"true\" type=");
    let info = FileInfo {
        path: "entity/model.xml",
        location: "component://app/entity/model.xml",
        component: "app",
        kind: ArtifactKind::Entity,
    };
    let file = extract(&info, &format!("<entities>{xml}</entities>")).unwrap();
    let mut index = MemoryIndex::default();
    index.artifacts = file.artifacts;
    index.refs = file.refs.into_iter().map(|row| (info.path.to_string(), row)).collect();
    index.resolve_all(&|_| true);
    let report = rules::lint(&model(&conf, &xml), &index);
    assert!(
        report
            .errors
            .iter()
            .any(|key| key.starts_with("deprecated-reference field:app.Grant.roleId ")),
        "{:?}",
        report.errors
    );
}

#[test]
fn catalog_name_collisions_and_mysql_key_limits() {
    let conf = MNode::parse_text(
        "conf.xml",
        &CONF.replace(r#"name="mysql""#, r#"name="mysql" character-set="utf8mb4""#),
    )
    .unwrap();
    let xml = r#"<entity entity-name="Large" package="app">
        <field name="a" type="text-medium" is-pk="true"/>
        <field name="b" type="text-medium" is-pk="true"/>
        <field name="c" type="text-medium" is-pk="true"/>
        <field name="d" type="text-medium" is-pk="true"/>
        <relationship type="one" related="app.Target"><key-map field-name="a" related="id"/></relationship>
        <relationship type="one" related="app.Target"><key-map field-name="b" related="id"/></relationship>
        <index name="TARGET"><index-field name="a"/></index>
    </entity>
    <entity package="app" entity-name="Target"><field name="id" type="text-medium" is-pk="true"/></entity>"#;
    let mut report = Report::default();
    rules::storage_rules(&model(&conf, xml), &Dialects::load(&conf).unwrap(), &mut report);
    for rule in [
        "duplicate-relation postgres",
        "duplicate-foreign-key mysql",
        "oversize-key mysql",
    ] {
        assert!(report.errors.iter().any(|e| e.starts_with(rule)), "{:?}", report.errors);
    }
}

#[test]
fn string_storage_and_identifier_collisions_are_physical() {
    let previous = capture(CONF, BASE);
    for option in [
        "collate=\"utf8mb4_bin\"",
        "character-set=\"utf8\"",
        "table-engine=\"InnoDB\"",
    ] {
        let settings = CONF.replace("name=\"mysql\"", &format!("name=\"mysql\" {option}"));
        let report = compare(&previous, &capture(&settings, BASE));
        assert_eq!(report.errors.len(), 1);
        assert!(report.errors.first().unwrap().starts_with("mysql table"));
    }
    let retyped = CONF.replacen("java-type=\"String\"", "java-type=\"Long\"", 1);
    assert_eq!(compare(&previous, &capture(&retyped, BASE)).errors.len(), 3);

    let settings = CONF.replace(
        r#"<database name="postgres"/>"#,
        r#"<database name="postgres"><name-replace original="ROLE_ID" replace="ACTOR_ID"/></database>"#,
    );
    let conf = MNode::parse_text("conf.xml", &settings).unwrap();
    let prefix = "p".repeat(62);
    let xml = BASE
        .replace("ROLE_ACTOR", &format!("{prefix}é"))
        .replace("<entity ", &format!("<entity table-name=\"{prefix}ö\" "));
    let mut report = Report::default();
    rules::storage_rules(&model(&conf, &xml), &Dialects::load(&conf).unwrap(), &mut report);
    assert!(report
        .errors
        .iter()
        .any(|e| e.starts_with("duplicate-relation postgres")));
    assert!(report.errors.iter().any(|e| e.starts_with("duplicate-column postgres")));
}

#[test]
fn nested_seed_values_refer_to_deprecated_fields() {
    let conf = MNode::parse_text("conf.xml", CONF).unwrap();
    let xml = BASE.replace("name=\"roleId\" type=", "name=\"roleId\" deprecated=\"true\" type=");
    let model = model(&conf, &xml);
    let row = MNode::parse_text(
        "data.xml",
        r#"<app.Grant actorId="a" roleId="r"><app.Grant actorId="b"><roleId>s</roleId></app.Grant></app.Grant>"#,
    )
    .unwrap();
    let mut hits = vec![];
    assert!(data::record(&row, &model, None, &mut |target| hits.push(target)));
    assert_eq!(hits, ["field:app.Grant.roleId"; 2]);
}

#[test]
fn shipped_grant_rows_name_their_period() {
    let conf = MNode::parse_text("conf.xml", CONF).unwrap();
    let xml = r#"<entity entity-name="UserGroupMember" package="moqui.security">
        <field name="userGroupMemberId" type="id" is-pk="true"/>
        <field name="userGroupId" type="id"/>
        <field name="userId" type="id"/>
    </entity>"#;
    let model = model(&conf, xml);
    let rows = MNode::parse_text(
        "data.xml",
        r#"<data>
            <moqui.security.UserGroupMember userGroupMemberId="SEED_UGM_1" userGroupId="G" userId="U"/>
            <moqui.security.UserGroupMember userGroupId="G" userId="V"/>
            <moqui.security.UserGroupMember userGroupMemberId="" userGroupId="G" userId="W"/>
        </data>"#,
    )
    .unwrap();
    let mut hits = vec![];
    for row in rows.child_iter() {
        assert!(data::record(&row, &model, None, &mut |target| hits.push(target)));
    }
    assert_eq!(hits, ["grant:moqui.security.UserGroupMember"; 2]);
}
