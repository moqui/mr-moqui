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
  <dictionary-type type="json" java-type="Map" default-sql-type="CLOB"/>
</database-list>"#;

const ENTITIES: &str = r#"<entities>
  <entity entity-name="Draft" package="app" custom-fields="true">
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

/// A date-time of a row that a find answers, given to `new Date`: by the names the row goes by, and not where a name is
/// bound to something else there.
#[test]
fn a_date_made_of_a_stored_time_is_found() {
    let text = r#"const member = ec.entity.find("app.Member").condition({siteId, partyId}).one()
new Date(member.fromDate) < cutoff
new Date(member?.fromDate)
new Date(member.partyId)
new Date(member.fromDate + 5)
new Date(ec.user.timestampMillis(member.fromDate))
const members = Array.from(ec.entity.find("app.Member").disableAuthz().list())
for (const row of members) {
    new Date(row.fromDate)
}
members.filter(one => new Date(one.fromDate) > now).map((one, index) => index)
ec.entity.find("app.Member").list().forEach((one) => { due = new Date(one.fromDate) })
new Date(members[0].fromDate)
new Date(one("app.Member", {siteId, partyId}).fromDate)
given.forEach(member => new Date(member.fromDate))
function at(member) { return new Date(member.fromDate) }
const count = ec.entity.find("app.Member").count()
new Date(count.fromDate)
const party = member.party
new Date(party.fromDate)
const draft = one("app.Draft", {draftId})
new Date(draft.fromDate)
let times = ec.entity.find("app.Member").list()
new Date(times[0].fromDate)
times = times.map(one => ({fromDate: ec.user.timestampMillis(one.fromDate)}))
times.forEach(one => new Date(one.fromDate))
let first = ec.entity.find("app.Member").one()
if (first.fromDate == null) first = {fromDate: 5}
new Date(first.fromDate)
const shown = {text(member) { return new Date(member.fromDate) }}
if (member) { new Date(member.fromDate) }
let sent = ec.entity.find("app.Member").list()
sent = sent.filter(row => new Date(row.fromDate) > now)
let more = ec.entity.find("app.Member").list()
if (cutoff) more = ec.entity.find("app.Member").condition({siteId}).list()
new Date(more[0].fromDate)
let late = null
late = ec.entity.find("app.Member").one()
new Date(late.fromDate)
if (cutoff) { more = more.map(one => ({fromDate: 5}))
    new Date(more[0].fromDate) }
new Date(more[0].fromDate)
var again = again || []
new Date(again.fromDate)
"#;
    let (findings, _) = lint_text("app/Spec.js", text, Source::Js, &model());
    assert!(findings.iter().all(|one| one.level == Level::Warning), "{findings:?}");
    let lines: Vec<String> = findings
        .iter()
        .map(|one| format!("{} {}", one.key.replace("app/Spec.js ", ""), one.line))
        .collect();
    let expected: Vec<String> = [2, 3, 9, 11, 12, 13, 14, 24, 29, 31, 33, 36, 39, 42]
        .iter()
        .map(|line| format!("new-date-of-stored-time app.Member fromDate {line}"))
        .collect();
    assert_eq!(lines, expected);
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

/// A key of a json field is a name of its own in a map; a name that is not a key, or of another field, is not, nor is
/// the json field itself.
#[test]
fn a_key_of_a_json_field_is_a_field_of_a_find_map() {
    let text = r#"ec.entity.find("app.Draft").condition({"customFields.severity": s, "customFields.no-key": n}).list()
ec.entity.find("app.Draft").condition({"body.severity": s}).list()
ec.entity.find("app.Draft").condition({draftId: id, "customFields.weight:number-decimal": w}).one()
ec.entity.find("app.Draft").condition({siteId: id, customFields: {severity: s}}).list()
"#;
    let (lines, _) = found(text, Source::Js);
    assert_eq!(
        lines,
        [
            "find-map-pk-drops 3 customFields.weight:number-decimal",
            "find-map-unknown-field 1 customFields.no-key",
            "find-map-unknown-field 2 body.severity",
            "find-map-unknown-field 4 customFields",
        ]
    );
}

/// A bulk change refuses a name that is no field when it runs, so it is found wherever the map is written: in the find, in
/// a constant, or in a call of the file's function that deletes by it.
#[test]
fn a_name_no_field_has_is_found_in_the_map_of_a_bulk_change() {
    let text = r#"ec.entity.find("app.Draft").condition({siteId: s, userId: u}).deleteAll()
ec.entity.find("app.Draft").condition({userId: u}).condition("siteId", s).disableAuthz().updateAll({siteId: t})
ec.entity.find("app.Draft").condition({draftId: d, userId: u})
    .purge()
const key = {siteId: s, userId: u}
ec.entity.find("app.Draft").condition(key).deleteAll()
ec.entity.find("app.Draft").condition(key).list()
const clear = (entity, conditions) => ec.entity.find(entity).condition(conditions).disableAuthz().deleteAll()
clear("app.Draft", {userId: u})
clear("app.Draft", key)
clear("app.Draft", {siteId: s})
function touch(entity, conditions, fields) {
    return find(entity, conditions).updateAll(fields)
}
touch("app.Member", {draftId: d}, {siteId: s})
const each = (entity, id) => ec.entity.find(entity).condition("siteId", id).deleteAll()
each("app.Draft", {nope: 1})
find("app.Draft", {userId: u}).updateAll({siteId: t})
"#;
    let (lines, _) = found(text, Source::Js);
    assert_eq!(
        lines,
        [
            "bulk-map-unknown-field 1 userId",
            "bulk-map-unknown-field 10 userId",
            "bulk-map-unknown-field 15 draftId",
            "bulk-map-unknown-field 18 userId",
            "bulk-map-unknown-field 2 userId",
            "bulk-map-unknown-field 3 userId",
            "bulk-map-unknown-field 6 userId",
            "bulk-map-unknown-field 9 userId",
        ]
    );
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
/// itself, so it is not read; one that deletes by the map is a bulk change.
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
        "const one = (entity, map) => ec.entity.find(entity).condition(map).one()\n\
         const clear = (entity, map) => ec.entity.find(entity).condition(map).deleteAll()\n;({one, clear})\n",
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
lib.clear(F + "Draft", {userId: u})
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
    assert_eq!(
        lines,
        [
            "bulk-map-unknown-field addon/app/service/Use.js:7",
            "find-map-pk-drops addon/app/service/Use.js:5",
            // their `one` helpers are copies of the library's too
            "script-lib-copy addon/app/service/Core.js:2",
            "script-lib-copy addon/app/service/Lib.js:1"
        ]
    );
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

/// Each library copy of a server script as `name library line`.
fn copies(path: &str, text: &str, source: Source) -> Vec<String> {
    let (findings, _) = lint_text(path, text, source, &model());
    findings
        .iter()
        .filter(|finding| finding.rule == library_copies::RULE)
        .map(|finding| {
            let library = finding.detail.split("ScriptLib's ").nth(1).unwrap_or_default();
            let library = library.split(':').next().unwrap_or_default();
            format!("{} {library} {}", finding.key.rsplit(' ').next().unwrap(), finding.line)
        })
        .collect()
}

#[test]
fn a_local_copy_of_a_library_function_is_found_by_its_name_and_shape() {
    let text = r#"const blank = value => value == null || String(value).trim() === ""
const text = (value) =>
    String(value ?? "")
        .trim()
function find(entity, conditions) {
    return ec.entity.find(entity).condition(conditions).disableAuthz()
}
const ms = value => (value == null ? null : Date.parse(String(value)))
const nowMs = () => ms(ec.user.nowTimestamp)
async function yes(value) { return value === true || value === "Y" }
const map = (list, fn) => list.map(fn)
const find2 = entity => ec.entity.find(entity)
const page = 3
const one = lib.one
const {text: label} = lib
const dec = value => Number(value)
// const blank = value => value.trim()
const quoted = "const json = value => JSON.parse(value)"
function work(p) {
    const json = value => JSON.parse(String(value))
    return json(p.body)
}
const call = (name, parameters) => ec.service.sync().name(name).parameters(parameters).call()
const call = (name, parameters) => ec.service.sync().name(name).parameters(parameters).disableAuthz().call()
const probe = (name, parameters) => isolated(() => ec.service.sync().name(name).parameters(parameters))
"#;
    assert_eq!(
        copies("addon/app/service/app/Thing.js", text, Source::Js),
        [
            "blank blank 1",
            "text text 2",
            "find find 5",
            "ms toMillis 8",
            "nowMs nowMillis 9",
            "yes yes 10",
            "json json 20",
            "call call 24",
            "probe probe 25"
        ]
    );
    let (findings, _) = lint_text("addon/app/service/app/Thing.js", text, Source::Js, &model());
    let find = findings
        .iter()
        .find(|finding| finding.detail.starts_with("find "))
        .unwrap();
    assert!(find.detail.contains("authorization off"), "{}", find.detail);
}

#[test]
fn the_rule_reads_server_scripts_and_not_the_library_or_tests() {
    let text = "const blank = value => value == null || String(value).trim() === \"\"\n";
    let xml = "<services>\n  <service verb=\"get\" noun=\"Thing\"><actions><script><![CDATA[\nconst blank = value => value == null || String(value).trim() === ''\n]]></script></actions></service>\n</services>\n";
    assert_eq!(
        copies("addon/app/service/app/Thing.js", text, Source::Js),
        ["blank blank 1"]
    );
    assert_eq!(
        copies("addon/app/service/app/Things.xml", xml, Source::Xml),
        ["blank blank 3"]
    );
    assert_eq!(
        copies("addon/app/screen/app/Thing.xml", xml, Source::Xml),
        ["blank blank 3"]
    );
    assert!(
        copies("addon/app/screen/app/js/Thing.js", text, Source::Js).is_empty(),
        "browser code"
    );
    assert!(
        copies("addon/app/test/service/Thing.js", text, Source::Js).is_empty(),
        "a test"
    );
    assert!(
        copies("base/framework/service/org/moqui/ScriptLib.js", text, Source::Js).is_empty(),
        "the library"
    );
    assert_eq!(
        copies("test/app/service/Thing.js", text, Source::Js),
        ["blank blank 1"],
        "the test set's components"
    );
}

/// The library's own definitions have the shapes the rule looks for, so a copy of any of them is found: every function
/// it gives but `denied` (Refusals.js's, given on).
#[test]
fn each_function_of_the_library_has_the_shape_of_its_copies() {
    let root =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/service/org/moqui");
    let text = std::fs::read_to_string(root.join("ScriptLib.js")).unwrap();
    let found: BTreeSet<String> = copies("addon/app/service/Copy.js", &text, Source::Js)
        .into_iter()
        .map(|copy| copy.split(' ').next().unwrap().to_string())
        .collect();
    let exported = text.rsplit(";({").next().unwrap();
    let given: BTreeSet<String> = exported
        .split(|char: char| !char.is_ascii_alphanumeric())
        .filter(|name| !name.is_empty() && *name != "denied")
        .map(str::to_string)
        .collect();
    assert_eq!(found, given);
}

#[test]
fn the_library_baseline_leaves_out_its_copies_and_names_those_gone() {
    let text =
        "const blank = value => value == null || String(value).trim() === \"\"\nconst yes = value => value === \"Y\"\n";
    let (findings, _) = lint_text("addon/app/service/app/Thing.js", text, Source::Js, &model());
    let mut report = Report {
        findings,
        ..Report::default()
    };
    let known: BTreeSet<String> = [
        "addon/app/service/app/Thing.js blank",
        "addon/app/service/app/Thing.js text",
        "addon/app/service/app/Unread.js text",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    apply_library_baseline(&mut report, &known, |entry| entry.contains("Thing.js"));
    assert_eq!(report.library_known, 1);
    assert_eq!(report.library_retired, ["addon/app/service/app/Thing.js text"]);
    assert_eq!(report.errors(), 1, "{}", report.render());
    assert!(report
        .render()
        .contains("retired script-lib-copy addon/app/service/app/Thing.js text"));
}

#[test]
fn the_library_baseline_is_sorted_with_no_repeated_entry() {
    let lines: Vec<&str> = library_copies::BASELINE
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    // no floor on its size, which only shrinks; it is read (while a copy is left in it)
    assert!(!lines.is_empty(), "the baseline has entries");
    assert!(lines.windows(2).all(|pair| pair[0] < pair[1]), "sorted, each once");
    assert!(lines.iter().all(|line| line.split(' ').count() == 2), "<file> <name>");
}

/// Writes the library copies of the whole component tree as a baseline file, for a new rule's first entries; never to
/// clear a failure (an entry is removed when its copy is, and a new copy is not added).
#[test]
#[ignore = "writes a library baseline: LIBRARY_BASELINE_OUT=<file> cargo test -p moqui-devkit --lib write_library_baseline -- --ignored"]
fn write_library_baseline() {
    let out = std::env::var("LIBRARY_BASELINE_OUT").expect("LIBRARY_BASELINE_OUT");
    let components = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components");
    let roots: Vec<PathBuf> = std::fs::read_dir(&components)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    let (report, _) = lint_files(&components, &roots, &model()).unwrap();
    let prefix = format!("{} ", library_copies::RULE);
    let entries: BTreeSet<&str> = report
        .findings
        .iter()
        .filter_map(|finding| finding.key.strip_prefix(&prefix))
        .collect();
    let mut text = String::from(library_copies::HEADER);
    for entry in entries {
        text.push_str(entry);
        text.push('\n');
    }
    std::fs::write(&out, text).unwrap();
}

/// The framework's components (`base` and `dev`) have no unmarked refusal and no dropped find map key (Big-Reviews1
/// 2.5, 2.8): the rules are errors there, so the framework's own regression run holds them. Their library copies are the
/// baseline's, which names none that is gone (Big-Reviews1 5.2).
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
    assert!(report.library_known > 0, "{}", report.render());
    assert!(report.library_retired.is_empty(), "{}", report.render());
}
