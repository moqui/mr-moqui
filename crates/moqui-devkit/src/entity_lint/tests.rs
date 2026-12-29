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

//! Small merged fixtures exercise the decisions in plans/archive/Data-Model-Review.md §2 and §7.

use super::*;
use crate::index::{extract::extract, FileInfo};
use crate::ArtifactKind;
use compatibility::{compare, snapshot, Snapshot};
use moqui_db::model::{EntityModel, GenericUse};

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
fn a_master_detail_names_a_relationship_and_a_master_of_the_related_entity() {
    let conf = MNode::parse_text("conf.xml", CONF).unwrap();
    let xml = r#"<entity entity-name="Card" package="app"><field name="cardId" type="id" is-pk="true"/>
        <master name="basic"/></entity>
      <entity entity-name="Method" package="app"><field name="methodId" type="id" is-pk="true"/>
        <field name="cardId" type="id"/>
        <relationship type="one" related="app.Card" short-alias="card"/>
        <master><detail relationship="card" use-master="basic"/>DETAIL</master></entity>"#;
    let index = MemoryIndex::default();
    let valid = rules::lint(&model(&conf, &xml.replace("DETAIL", "")), &index);
    assert!(
        !valid.errors.iter().any(|key| key.starts_with("master-detail")),
        "{:?}",
        valid.errors
    );
    // a detail whose relationship was removed, and a nested one below a relationship that is there
    let removed = rules::lint(
        &model(
            &conf,
            &xml.replace(
                "DETAIL",
                r#"<detail relationship="giftCard"/><detail relationship="card"><detail relationship="owner"/></detail>"#,
            ),
        ),
        &index,
    );
    assert!(removed
        .errors
        .contains("master-detail-relationship app.Method#default/giftCard"));
    assert!(removed
        .errors
        .contains("master-detail-relationship app.Card#default/card/owner"));
    let unknown_master = rules::lint(
        &model(
            &conf,
            &xml.replace("DETAIL", "")
                .replace("<master name=\"basic\"/>", "<master name=\"full\"/>"),
        ),
        &index,
    );
    assert!(unknown_master
        .errors
        .contains("master-detail-use-master app.Method#default/card basic"));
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

/// Each change §2 lists as not safe, from a snapshot of a released model, is reported on every dialect, and the two
/// safe ones beside them are not (`./moq compat-check` runs this comparison against compatibility/<version>/).
#[test]
fn every_unsafe_change_of_section_2_is_reported_against_a_snapshot() {
    let released = r#"<entity entity-name="Grant" package="app">
        <field name="actorId" type="id" is-pk="true"/>
        <field name="roleId" type="id" is-pk="true"/>
        <field name="note" type="text-medium"/>
        <field name="ownerId" type="id"/>
        <index name="ROLE_ACTOR"><index-field name="roleId"/><index-field name="actorId"/></index>
    </entity>
    <entity entity-name="Owner" package="app"><field name="ownerId" type="id" is-pk="true"/></entity>"#;
    let snapshot = capture(CONF, released);
    // A snapshot is read back from its file: what is compared is what a release froze.
    let snapshot = through_file(&snapshot, "released");
    let grant_end = "<index name=\"ROLE_ACTOR\">";
    let add = |field: &str| released.replacen(grant_end, &format!("{field}{grant_end}"), 1);
    for (change, changed, reported) in [
        (
            "a field added to the key",
            add(r#"<field name="seqId" type="id" is-pk="true"/>"#),
            "ordered primary key",
        ),
        (
            "a field taken out of the key",
            released.replacen(r#"name="roleId" type="id" is-pk="true""#, r#"name="roleId" type="id""#, 1),
            "ordered primary key",
        ),
        (
            "a field's type",
            released.replacen(r#"name="note" type="text-medium""#, r#"name="note" type="id""#, 1),
            "Grant.note: removed or changed column",
        ),
        (
            "a new not-null field",
            add(r#"<field name="kindId" type="id" not-null="true"/>"#),
            "Grant.kindId: new required column",
        ),
        (
            "not-null added to a field",
            released.replacen(r#"name="note" type="text-medium""#, r#"name="note" type="text-medium" not-null="true""#, 1),
            "Grant.note: removed or changed column",
        ),
        (
            "a new unique index",
            add(r#"<index name="NOTE_ONCE" unique="true"><index-field name="note"/></index>"#),
            "NOTE_ONCE: new unique index",
        ),
        (
            "a removed field",
            released.replacen(r#"<field name="note" type="text-medium"/>"#, "", 1),
            "Grant.note: removed or changed column",
        ),
        (
            "a removed entity",
            released.replacen(
                r#"<entity entity-name="Owner" package="app"><field name="ownerId" type="id" is-pk="true"/></entity>"#,
                "",
                1,
            )
            .replacen(r#"<field name="ownerId" type="id"/>"#, "", 1),
            "app.Owner: removed entity",
        ),
        (
            "a new foreign key on a table older members write",
            add(r#"<relationship type="one" related="app.Owner"><key-map field-name="ownerId"/></relationship>"#),
            "new foreign key involves an existing table",
        ),
    ] {
        let errors = compare(&snapshot, &capture(CONF, &changed)).errors;
        for dialect in ["postgres", "mysql8", "mysql"] {
            assert!(
                errors
                    .iter()
                    .any(|err| err.starts_with(&format!("{dialect} "))
                        && err.to_lowercase().contains(&reported.to_lowercase())),
                "{change} on {dialect}: {errors:?}"
            );
        }
    }
    // the safe changes beside them (PostgreSQL folds the index names): a new nullable field, and a new plain index left for review
    let safe =
        add(r#"<field name="comments" type="text-medium"/><index name="NOTE_FIND"><index-field name="note"/></index>"#);
    let report = compare(&snapshot, &capture(CONF, &safe));
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.review.len(), 3, "{:?}", report.review);
    assert!(report
        .review
        .iter()
        .all(|r| r.to_lowercase().contains("note_find: plan index creation")));
}

/// Write a snapshot to a file of a temporary directory and read it back.
fn through_file(snapshot: &Snapshot, name: &str) -> Snapshot {
    let dir = std::env::temp_dir().join(format!("moqui-compat-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("snapshot.json");
    let _ = std::fs::remove_file(&file);
    snapshot.write(&file).unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    // compact, one entity a line
    assert!(text.lines().any(|line| line.starts_with("\"app.Grant\":{")), "{text}");
    let read = Snapshot::read(&file).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    read
}

/// An application snapshot over the framework's holds only what differs, and reads back whole: a framework entity an
/// add-on extends is in it, and a change to either kind of entity is reported.
#[test]
fn an_application_snapshot_holds_only_what_differs_from_its_base() {
    let framework = BASE;
    let addon = r#"<entity entity-name="Order" package="shop"><field name="orderId" type="id" is-pk="true"/></entity>
        <extend-entity entity-name="Grant" package="app"><field name="shopId" type="id"/></extend-entity>"#;
    let apps = format!("{framework}{addon}");
    let dir = std::env::temp_dir().join(format!("moqui-compat-base-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    capture(CONF, framework).write(&dir.join("framework.json")).unwrap();
    let base = Snapshot::read(&dir.join("framework.json")).unwrap();
    let lone = r#"<entity entity-name="Lone" package="app"><field name="loneId" type="id" is-pk="true"/></entity>"#;
    let with_lone = capture(CONF, &format!("{apps}{lone}"));
    // the base must hold the same dictionary and dialects
    with_lone
        .over(&base, "framework.json")
        .unwrap()
        .write(&dir.join("apps.json"))
        .unwrap();
    let text = std::fs::read_to_string(dir.join("apps.json")).unwrap();
    assert!(text.contains("\"base\":\"framework.json\""), "{text}");
    assert!(text.contains("\"shop.Order\":") && text.contains("\"app.Grant\":") && text.contains("\"app.Lone\":"));
    let frozen = Snapshot::read(&dir.join("apps.json")).unwrap();
    let current = format!("{apps}{lone}");
    assert!(compare(&frozen, &capture(CONF, &current)).errors.is_empty());
    let dropped = compare(
        &frozen,
        &capture(CONF, &current.replace(r#"<field name="shopId" type="id"/>"#, "")),
    )
    .errors;
    assert!(
        dropped
            .iter()
            .any(|e| e.contains("app.Grant.shopId: removed or changed column")),
        "{dropped:?}"
    );
    let retyped = compare(
        &frozen,
        &capture(
            CONF,
            &current.replace(r#"name="orderId" type="id""#, r#"name="orderId" type="text-medium""#),
        ),
    )
    .errors;
    assert!(
        retyped
            .iter()
            .any(|e| e.contains("shop.Order.orderId: removed or changed column")),
        "{retyped:?}"
    );
    // a base that is not a file beside it is refused
    std::fs::write(
        dir.join("other.json"),
        text.replace("\"base\":\"framework.json\"", "\"base\":\"../framework.json\""),
    )
    .unwrap();
    assert!(Snapshot::read(&dir.join("other.json")).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A dialect's type map or options changing is reported though no definition changed.
#[test]
fn a_dialect_option_change_is_reported() {
    let old = capture(CONF, BASE);
    let no_indexes = CONF.replace(
        r#"<database name="mysql"/>"#,
        r#"<database name="mysql" use-indexes="false"/>"#,
    );
    let errors = compare(&old, &capture(&no_indexes, BASE)).errors;
    assert!(
        errors
            .iter()
            .any(|e| e == "mysql naming, index or foreign key options changed"),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|e| e.contains("mysql app.Grant.ROLE_ACTOR: removed or changed index")),
        "{errors:?}"
    );
}

/// A field, its index and foreign key, and an entity go without an error once a release had them deprecated. One that was
/// not, or that may not be empty, is still an error.
#[test]
fn what_a_release_deprecated_may_go_in_the_next() {
    let released = r#"<entity entity-name="Grant" package="app">
        <field name="grantId" type="id" is-pk="true"/>
        <field name="ownerId" type="id" deprecated="true"/>
        <field name="note" type="text-medium"/>
        <field name="codeText" type="text-medium" not-null="true" deprecated="true"/>
        <relationship type="one" related="app.Owner"/>
        <index name="GRANT_OWNER"><index-field name="ownerId"/><index-field name="note"/></index>
    </entity>
    <entity entity-name="Owner" package="app"><field name="ownerId" type="id" is-pk="true"/></entity>
    <entity entity-name="Old" package="app" deprecated="true"><field name="oldId" type="id" is-pk="true"/></entity>"#;
    let snapshot = through_file(&capture(CONF, released), "deprecated");
    let cut = |text: &str, parts: &[&str]| {
        parts.iter().fold(text.to_string(), |text, part| {
            assert!(text.contains(part), "{part}");
            text.replacen(part, "", 1)
        })
    };
    let owner = [
        r#"<field name="ownerId" type="id" deprecated="true"/>"#,
        r#"<relationship type="one" related="app.Owner"/>"#,
        r#"<index name="GRANT_OWNER"><index-field name="ownerId"/><index-field name="note"/></index>"#,
        r#"<entity entity-name="Old" package="app" deprecated="true"><field name="oldId" type="id" is-pk="true"/></entity>"#,
    ];
    let report = compare(&snapshot, &capture(CONF, &cut(released, &owner)));
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    for retired in ["app.Grant.ownerId: retired", "app.Old: retired"] {
        assert!(
            report.review.iter().any(|line| line.contains(retired)),
            "{retired}: {:?}",
            report.review
        );
    }
    // only the mark changed: nothing to report
    let unmarked = released.replace(r#" deprecated="true""#, "");
    assert!(compare(&snapshot, &capture(CONF, &unmarked)).errors.is_empty());
    for (part, field) in [
        (r#"<field name="note" type="text-medium"/>"#, "app.Grant.note: removed"),
        (
            r#"<field name="codeText" type="text-medium" not-null="true" deprecated="true"/>"#,
            "app.Grant.codeText: removed",
        ),
    ] {
        let changed = cut(released, &[owner[2], part]);
        let errors = compare(&snapshot, &capture(CONF, &changed)).errors;
        assert!(errors.iter().any(|line| line.contains(field)), "{field}: {errors:?}");
    }
}

/// A foreign key between a log and any other entity is an error, either way round; one between logs, or `one-nofk`, is not.
#[test]
fn a_foreign_key_to_or_from_a_log_is_reported() {
    let conf = MNode::parse_text("conf.xml", CONF).unwrap();
    let xml = r#"<entity entity-name="Log" package="app" use="logging"><field name="logId" type="id" is-pk="true"/>
            <field name="ownerId" type="id"/><field name="otherId" type="id"/>
            <relationship type="one" related="app.Owner"/>
            <relationship type="one" title="Other" related="app.Log"><key-map field-name="otherId" related="logId"/></relationship>
        </entity>
        <entity entity-name="Owner" package="app"><field name="ownerId" type="id" is-pk="true"/>
            <field name="logId" type="id"/><field name="lastLogId" type="id"/>
            <relationship type="one" related="app.Log"/>
            <relationship type="one-nofk" title="Last" related="app.Log"><key-map field-name="lastLogId" related="logId"/></relationship>
        </entity>"#;
    let report = rules::lint(&model(&conf, xml), &MemoryIndex::default());
    let errors: Vec<_> = report
        .errors
        .iter()
        .filter(|e| e.starts_with("log-foreign-key"))
        .collect();
    assert_eq!(
        errors,
        ["log-foreign-key app.Log.app.Owner", "log-foreign-key app.Owner.app.Log"]
    );
}

/// LocalizedEntityField's key fits a MySQL utf8mb4 index (768 characters): with `pkValue` `text-short` it is 636, where
/// three `text-medium` parts and the locale were 828 and the table was refused (Data-Model-Review, Mechanical).
#[test]
fn localized_entity_field_key_fits_a_mysql_index() {
    let framework = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let conf = MNode::parse_file(framework.join("conf/MoquiDefaultConf.xml")).unwrap();
    let document = MNode::parse_file(framework.join("entity/BasicEntities.xml")).unwrap();
    let model = EntityModel::load(&conf, &[document]).unwrap();
    assert!(model.entity_full("moqui.basic.LocalizedEntityField").is_some());
    let mut report = Report::default();
    rules::storage_rules(&model, &Dialects::load(&conf).unwrap(), &mut report);
    let oversize: Vec<_> = report
        .errors
        .iter()
        .filter(|e| e.starts_with("oversize-key") && e.contains("LocalizedEntityField"))
        .collect();
    assert!(oversize.is_empty(), "{oversize:?}");
}

/// A seed value longer than its field's type holds loads on PostgreSQL, whose `text-medium` has no bound, and on MySQL
/// stops its file and then every file that names its rows: it is refused, in an attribute and in a child element.
#[test]
fn a_seed_text_longer_than_its_type_is_refused() {
    let conf = MNode::parse_text("conf.xml", CONF).unwrap();
    let xml = r#"<entity entity-name="Note" package="app"><field name="noteId" type="id" is-pk="true"/>
        <field name="words" type="text-medium"/><field name="seen" type="date-time"/></entity>"#;
    let model = model(&conf, xml);
    let hits = |words: &str, body: &str| {
        let text = format!(r#"<app.Note noteId="N" words="{words}" seen="{body}"/>"#);
        let row = MNode::parse_text("data.xml", &text).unwrap();
        let mut hits = Vec::new();
        assert!(data::record(&row, &model, None, &mut |target| hits.push(target)));
        hits
    };
    let (most, over) = ("é".repeat(255), "é".repeat(256));
    assert!(hits(&most, &over).is_empty());
    assert_eq!(hits(&over, ""), ["long:app.Note.words"]);
    let row = format!(r#"<app.Note noteId="N"><words>{over}</words></app.Note>"#);
    let row = MNode::parse_text("data.xml", &row).unwrap();
    let mut nested = Vec::new();
    assert!(data::record(&row, &model, None, &mut |target| nested.push(target)));
    assert_eq!(nested, ["long:app.Note.words"]);
}

/// An entity that holds a credential says what the generic tools may do with it, and an extension only closes it more.
#[test]
fn an_entity_with_a_credential_says_its_generic_access() {
    let conf = MNode::parse_text("conf.xml", CONF).unwrap();
    let index = MemoryIndex::default();
    let entity = |said: &str, field: &str| {
        format!(
            r#"<entity entity-name="Pass" package="app"{said}><field name="passId" type="id" is-pk="true"/>
            <field name="{field}" type="text-medium"/></entity>"#
        )
    };
    let finds = |xml: &str| {
        rules::lint(&model(&conf, xml), &index)
            .errors
            .iter()
            .any(|key| key.starts_with("credential-without-generic-access app.Pass"))
    };
    for field in ["tokenHash", "oneTimePinHash", "runAsUserId", "accessToken"] {
        assert!(finds(&entity("", field)), "{field}");
        for said in ["any", "read", "none"] {
            assert!(
                !finds(&entity(&format!(" generic-access=\"{said}\""), field)),
                "{field} {said}"
            );
        }
    }
    assert!(!finds(&entity("", "contentHash")));
    let extended = |own: &str, more: &str| {
        let xml = format!(
            "{}<extend-entity entity-name=\"Pass\" package=\"app\" generic-access=\"{more}\"/>",
            entity(&format!(" generic-access=\"{own}\""), "tokenHash")
        );
        model(&conf, &xml).entity_full("app.Pass").unwrap().generic_access
    };
    assert_eq!(extended("read", "none"), Some(GenericUse::Closed));
    assert_eq!(extended("none", "any"), Some(GenericUse::Closed));
}
