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

//! The script rules on small fixtures, and the framework's own components held to them.

use std::path::PathBuf;

use moqui_db::model::EntityModel;
use moqui_lib::node::MNode;

use super::*;

const CONF: &str = r#"<database-list>
  <dictionary-type type="id" java-type="String" default-sql-type="VARCHAR(40)"/>
  <dictionary-type type="date-time" java-type="Timestamp" default-sql-type="TIMESTAMP"/>
  <dictionary-type type="text-medium" java-type="String" default-sql-type="VARCHAR(255)"/>
</database-list>"#;

const ENTITIES: &str = r#"<entities>
  <entity entity-name="Draft" package="app">
    <field name="draftId" type="id" is-pk="true"/>
    <field name="siteId" type="id"/>
    <field name="partyId" type="id"/>
    <field name="body" type="text-medium"/>
  </entity>
  <entity entity-name="Member" package="app">
    <field name="siteId" type="id" is-pk="true"/>
    <field name="partyId" type="id" is-pk="true"/>
    <field name="fromDate" type="date-time"/>
  </entity>
</entities>"#;

fn model() -> EntityModel {
    let conf = MNode::parse_text("conf.xml", CONF).unwrap();
    let document = MNode::parse_text("entities.xml", ENTITIES).unwrap();
    let model = EntityModel::load(&conf, &[document]).unwrap();
    assert!(model.problems().is_empty(), "{:?}", model.problems());
    model
}

/// Each finding as `rule line keys`.
fn found(text: &str, source: Source) -> (Vec<String>, usize) {
    let (findings, unresolved) = lint_text("app/Spec.js", text, source, &model());
    let mut lines: Vec<String> = findings
        .iter()
        .map(|finding| {
            format!(
                "{} {} {}",
                finding.rule,
                finding.line,
                finding.key.rsplit(' ').next().unwrap()
            )
        })
        .collect();
    lines.sort();
    (lines, unresolved)
}

#[test]
fn a_refusal_thrown_without_its_mark_is_found() {
    let text = r#"function denied() {
    throw new Error("PERMISSION_DENIED: X is required")
}
throw Object.assign(new Error('PERMISSION_DENIED: Y'), ec.message.errorMark("unauthorized"))
const error = new Error("PERMISSION_DENIED: Z")
error.moquiRefusal = true
const plain = new Error("PERMISSION_DENIED: W")
plain.reason = "PERMISSION_DENIED"
// throw new Error("PERMISSION_DENIED in a comment")
const text = "new Error('PERMISSION_DENIED in a string')"
throw new Error("Unknown operation")
throw new Error(`PERMISSION_DENIED: ${name}`)
throw new Error(ec.l10n.localize('PERMISSION_DENIED: Sales targets are set by the sales managers'))
throw new Error(L("PERMISSION_DENIED: localized"))
throw Object.assign(new Error(L("PERMISSION_DENIED: marked")), ec.message.errorMark("unauthorized"))
throw new Error(Label("PERMISSION_DENIED: another call"))
"#;
    let (findings, _) = lint_text("app/Spec.js", text, Source::Js, &model());
    let lines: Vec<(usize, Level)> = findings.iter().map(|finding| (finding.line, finding.level)).collect();
    assert_eq!(
        lines,
        [
            (2, Level::Error),
            (7, Level::Error),
            (12, Level::Error),
            (13, Level::Error),
            (14, Level::Error)
        ],
        "{findings:#?}"
    );
    // an add-on component's refusals are errors too
    let (findings, _) = lint_text("addon/app/Spec.js", text, Source::Js, &model());
    assert_eq!(findings.len(), 5);
    assert!(
        findings.iter().all(|finding| finding.level == Level::Error),
        "{findings:#?}"
    );
}

#[test]
fn a_literal_find_map_with_a_key_no_field_has_or_beside_the_whole_key_is_found() {
    let text = r#"const DRAFT = "app.Draft"
const M = "app."
const E = {MEMBER: "app.Member", OTHER: M}
const one = (entity, conditions) => ec.entity.find(entity).condition(conditions).disableAuthz().one()
const rows = (entity, conditions) => Array.from(ec.entity.find(entity).condition(conditions).list())
ec.entity.find("app.Draft").condition({draftId: id, siteId}).one()
ec.entity.find("Draft").condition({draftId: id}).useCache(true).one()
ec.entity.find(DRAFT).condition({siteId, userId: u}).list()
one(DRAFT, {draftId: id, partyId: p})
rows(M + "Member", {siteId: s, "pageRole": r})
rows(E.MEMBER, {siteId: s, partyId: p, fromDate: d})
one(E.MEMBER, {
    siteId: s,
    partyId: p,
    fromDate: d
})
ec.entity.find("app.Draft").condition({draftId: id}).condition("siteId", s).one()
lib.oneWith("app.Draft", {draftId: id}, {siteId: s})
ec.entity.find("app.Draft").condition({draftId: id, ...rest}).forUpdate(true).one()
one(entityName, {anything: 1})
one("app.Nothing", {a: 1})
const found = list.find(row => row.draftId === id)
// one("app.Draft", {nope: 1})
"#;
    let (lines, unresolved) = found(text, Source::Js);
    assert_eq!(
        lines,
        [
            "find-map-pk-drops 12 fromDate",
            "find-map-pk-drops 6 siteId",
            "find-map-pk-drops 9 partyId",
            "find-map-unknown-field 10 pageRole",
            "find-map-unknown-field 8 userId",
        ]
    );
    assert_eq!(unresolved, 1, "app.Nothing");
}

#[test]
fn a_helper_that_applies_each_entry_or_takes_the_first_row_drops_nothing_beside_the_key() {
    let text = r#"const one = (entity, map) => {
    let find = ec.entity.find(entity)
    for (const [field, value] of Object.entries(map)) find = find.condition(field, value)
    return find.one()
}
function first(entity, conditions) {
    return Array.from(ec.entity.find(entity).condition(conditions).list())[0] || null
}
one("app.Draft", {draftId: id, siteId: s})
first("app.Draft", {draftId: id, siteId: s, userId: u})
"#;
    let (lines, _) = found(text, Source::Js);
    assert_eq!(lines, ["find-map-unknown-field 10 userId"]);
}

#[test]
fn a_constant_is_the_nearest_declaration_whose_block_holds_the_use() {
    let text = r#"const A = "app.Member"
function first() {
    const A = "app.Draft"
    return ec.entity.find(A).condition({draftId: id, userId: u}).list()
}
function second() {
    return ec.entity.find(A).condition({siteId: s, draftId: d}).list()
}
function third(row) {
    return ec.entity.find(row.entityName).condition({nope: 1}).list()
}
const row = {entityName: "app.Draft"}
"#;
    let (lines, _) = found(text, Source::Js);
    assert_eq!(
        lines,
        ["find-map-unknown-field 4 userId", "find-map-unknown-field 7 draftId"]
    );
}

/// A helper and a constant taken from another file are read as that file defines them: a `one` that passes the map
/// drops the fields beside the key; one that applies each entry drops nothing, and refuses a name that is no field
/// itself, so it is not read.
#[test]
fn a_helper_or_constant_taken_from_another_file_is_read_there() {
    let dir = std::env::temp_dir().join(format!("moqui-script-lint-{}", std::process::id()));
    let service = dir.join("components/addon/app/service");
    std::fs::create_dir_all(&service).unwrap();
    std::fs::write(
        service.join("Core.js"),
        r#"const F = "app."
const one = (entity, fields) => {
    let f = ec.entity.find(entity)
    for (const [name, value] of Object.entries(fields)) f = f.condition(name, value)
    return f.one()
}
;({F, one})
"#,
    )
    .unwrap();
    std::fs::write(
        service.join("Lib.js"),
        "const one = (entity, map) => ec.entity.find(entity).condition(map).one()\n;({one})\n",
    )
    .unwrap();
    std::fs::write(
        service.join("Use.js"),
        r#"const core = ec.resource.script("component://app/service/Core.js")
const {F, one: row} = core
const lib = ec.resource.script("component://app/service/Lib.js")
row(F + "Draft", {draftId: id, siteId: s})
lib.one(F + "Draft", {draftId: id, siteId: s})
row(F + "Draft", {draftId: id, userId: u})
"#,
    )
    .unwrap();
    let report = lint_tree(&dir.join("components"), &[dir.join("components/addon")], &model()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let mut lines: Vec<String> = report
        .findings
        .iter()
        .map(|finding| format!("{} {}:{}", finding.rule, finding.path, finding.line))
        .collect();
    lines.sort();
    assert_eq!(lines, ["find-map-pk-drops addon/app/service/Use.js:5"]);
}

#[test]
fn an_xml_files_scripts_and_attribute_expressions_are_read() {
    let text = r#"<services>
    <service verb="get" noun="Draft">
        <description>The user's draft, with the "body" (a description's quote is no string)</description>
        <actions><script><![CDATA[
            const row = ec.entity.find("app.Draft").condition({draftId: id, siteId: s}).one()
            if (!row) throw new Error("PERMISSION_DENIED: not yours")
        ]]></script>
            <set field="rows" from="ec.entity.find(&quot;app.Draft&quot;).condition({nope: 1}).list()"/>
            <if condition="a &gt; b"><script>ec.entity.find('app.Member').condition({siteId: s, partyId: p, fromDate: d}).one()</script></if>
        </actions>
    </service>
</services>"#;
    let (lines, _) = found(text, Source::Xml);
    assert_eq!(
        lines,
        [
            "find-map-pk-drops 5 siteId",
            "find-map-pk-drops 9 fromDate",
            "find-map-unknown-field 8 nope",
            "unmarked-refusal 6 yours\")",
        ]
    );
}

#[test]
fn a_baseline_leaves_out_the_errors_it_holds_and_counts_those_gone() {
    let text = r#"ec.entity.find("app.Draft").condition({draftId: id, siteId}).one()
ec.entity.find("app.Draft").condition({userId: u}).list()
throw new Error("PERMISSION_DENIED: W")
"#;
    let (findings, _) = lint_text("addon/app/Spec.js", text, Source::Js, &model());
    let mut report = Report {
        findings,
        ..Report::default()
    };
    let known: BTreeSet<String> = [
        "find-map-pk-drops addon/app/Spec.js app.Draft siteId".to_string(),
        "find-map-unknown-field addon/app/Gone.js app.Draft userId".to_string(),
        r#"unmarked-refusal addon/app/Spec.js new Error("PERMISSION_DENIED: W")"#.to_string(),
    ]
    .into();
    report.apply_baseline(&known);
    assert_eq!(
        (report.errors(), report.known, report.retired),
        (1, 2, 1),
        "{}",
        report.render()
    );
    assert_eq!(report.findings.len(), 1, "the unknown field stays");
}

/// The framework's components (`base` and `dev`) have no unmarked refusal and no dropped find map key (Big-Reviews1
/// 2.5, 2.8): the rules are errors there, so the framework's own regression run holds them.
#[test]
fn the_framework_components_pass_the_script_rules() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime");
    let base = root.join("components/base");
    let conf = MNode::parse_file(base.join("framework/conf/MoquiDefaultConf.xml")).unwrap();
    let dev = root.join("components/dev");
    let entity_dirs = [
        base.join("framework/entity"),
        base.join("agent-code/entity"),
        dev.join("dev-aide/entity"),
        dev.join("example/entity"),
        dev.join("template/entity"),
    ];
    let dirs: Vec<&std::path::Path> = entity_dirs.iter().map(PathBuf::as_path).collect();
    let model = EntityModel::load_directories(&conf, &dirs).unwrap();
    let report = lint_tree(&root.join("components"), &[base, dev], &model).unwrap();
    assert!(report.files > 1000, "{} files", report.files);
    assert_eq!(report.errors(), 0, "{}", report.render());
}
