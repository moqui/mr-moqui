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

//! `type="json"` fields (docs/data/Custom-Fields.md) on the embedded Postgres, and (ignored, as they need a server) on
//! MySQL or MariaDB: the checks of `moqui_entity::testing::json_fields`, and on Postgres the plans the planner makes.

#![cfg(any(all(unix, feature = "embedded-postgres"), feature = "mysql"))]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use moqui_core::driver::DbDriver;
use moqui_core::entity::EntityFacade;
use moqui_core::testing::json_fields as checks;
use moqui_core::transaction::PoolConfig;

fn framework() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework")
}

fn pool() -> PoolConfig {
    PoolConfig {
        min: 0,
        max: 8,
        reserve: 2,
        acquire_timeout: Duration::from_secs(30),
        ..Default::default()
    }
}

/// `ready` is the query for how many usable indexes `TEST_CUSTOM` has with a name like the text it binds.
fn check_all(facade: &EntityFacade, driver: &Arc<dyn DbDriver>, ready: &str) {
    facade.check_tables(&checks::ENTITIES).unwrap();
    checks::check_finds(facade);
    checks::check_hostile_names(facade);
    checks::check_key_indexes(facade);
    checks::check_index_in_transaction(facade);
    checks::check_index_races(facade, &|name| {
        let name = moqui_lib::object::Value::string(format!("{name}%"));
        let rows = driver.connect().unwrap().query(ready, &[name]).unwrap();
        moqui_lib::object::to_plain_string(&rows[0].columns[0].1)
            .parse()
            .unwrap()
    });
    checks::check_writes(facade);
    checks::check_set_values(facade);
    checks::check_removals(facade);
    checks::check_typed_writes(facade);
    checks::check_cached_lists(facade);
    checks::check_concurrent_writes(facade);
    checks::check_same_key(facade);
    checks::check_numbers_for_text(facade);
}

#[cfg(all(unix, feature = "embedded-postgres"))]
#[test]
fn json_fields_on_postgres() {
    use moqui_host::db::embedded::EmbeddedCluster;
    use moqui_host::db::entity_facade::open_entity_facade;

    let _lock = crate::common::shared();
    let dir = crate::common::temp_dir("moqui-json-fields");
    let _guard = crate::common::DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let driver: Arc<dyn DbDriver> = Arc::new(driver);
    let facade = open_entity_facade(&framework(), Arc::clone(&driver), pool()).unwrap();
    let ready = "SELECT COUNT(*) AS indexes FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid \
                 WHERE i.indrelid = 'test_custom'::regclass AND i.indisvalid AND c.relname LIKE ?";
    check_all(&facade, &driver, ready);
    an_invalid_index_is_made_again(&facade, &cluster);
    plans_use_the_indexes(&facade, &driver);
    checks::check_index_wait(&facade, Duration::from_millis(700));
    scripts_services_and_data_files(&facade, &driver, &dir);
    an_etl_lookup_answers_one_key(&facade);
    drop(facade);
    drop(cluster);
}

/// What scripts, entity-auto services, the entity REST calls and data files do with a json field.
#[cfg(all(unix, feature = "embedded-postgres"))]
fn scripts_services_and_data_files(facade: &EntityFacade, driver: &Arc<dyn DbDriver>, dir: &std::path::Path) {
    let others = [
        "moqui.security.ArtifactTarpit",
        "moqui.security.ArtifactAuthz",
        "moqui.security.ArtifactGroupMember",
        "moqui.entity.document.DataDocument",
        "moqui.entity.document.DataDocumentField",
        "moqui.entity.document.DataDocumentRelAlias",
        "moqui.entity.document.DataDocumentCondition",
        "moqui.entity.feed.DataFeed",
        "moqui.entity.feed.DataFeedDocument",
        "moqui.entity.feed.DataFeedPending",
    ];
    facade.check_tables(&others).unwrap();
    // what a request reads and writes, and an export has, are the defined keys
    let keys = [
        ("severity", "CftText"),
        ("weight", "CftDecimal"),
        ("tags", "CftChoices"),
        ("note", "CftText"),
        ("size", "CftDecimal"),
    ];
    checks::define(facade, checks::CUSTOM, &keys);
    let runtime = dir.join("runtime");
    let component = runtime.join("components/addon/jsonfields");
    std::fs::create_dir_all(component.join("service/jsonfields")).unwrap();
    std::fs::write(
        runtime.join("components/components.xml"),
        r#"<components><component-dir location="addon"/></components>"#,
    )
    .unwrap();
    std::fs::write(component.join("component.xml"), r#"<component name="jsonfields"/>"#).unwrap();
    std::fs::write(component.join("service/jsonfields/Fields.xml"), INDEX_SERVICE).unwrap();
    let factory = moqui_core::context::ExecutionContextFactory::boot_with_framework(&runtime, framework()).unwrap();
    moqui_host::db::entity_facade::attach(&factory, facade.clone());
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    moqui_core::entity::load_feed::add_eca_rules(
        facade,
        r#"<eecas><eeca id="TestCustomRule" entity="moqui.test.TestCustom" on-create="true" on-update="true" run-before="true">
            <condition><expression>entityValue.testMedium === "ruled"</expression></condition>
            <actions><script>
                entityValue.customFields = {"weight:number-decimal": "7.50", severity: null, ruled: "Y"};
            </script></actions>
        </eeca></eecas>"#,
    )
    .unwrap();
    moqui_core::script::run_script(SCRIPT).unwrap_or_else(|err| panic!("{err}"));
    moqui_core::script::run_script(BULK).unwrap_or_else(|err| panic!("{err}"));
    for (condition, named) in [
        (r#"<econdition field-name="customFields"/>"#, "customFields.severity"),
        (
            r#"<econditions><econdition field-name="customFields" from="{severity: 'high'}"/></econditions>"#,
            "customFields.severity",
        ),
        (
            r#"<econdition-object field="{testMedium: 'bulk', customFields: {severity: 'high'}}"/>"#,
            "customFields.severity",
        ),
        (r#"<econdition-object field="context"/>"#, "customFields.severity"),
        (r#"<econdition-object field="{testMedum: 'bulk'}"/>"#, "testMedum"),
    ] {
        let delete = format!(
            r#"<actions><set field="testMedium" value="bulk"/><set field="customFields" from="{{severity: 'high'}}"/>
            <entity-delete-by-condition entity-name="moqui.test.TestCustom">
                <econdition field-name="testMedium" value="bulk"/>{condition}</entity-delete-by-condition></actions>"#
        );
        let refused = moqui_core::script::run_actions(&delete).unwrap_err().to_string();
        assert!(refused.contains(named), "{condition}: {refused}");
    }

    let made = || {
        let sql = "SELECT COUNT(*) AS indexes FROM pg_class WHERE relkind = 'i' AND relname LIKE 'jk_oncommit%'";
        let rows = driver.connect().unwrap().query(sql, &[]).unwrap();
        moqui_lib::object::to_plain_string(&rows[0].columns[0].1) == "1"
    };
    assert!(!made());
    moqui_core::script::run_script(INDEX_ON_COMMIT).unwrap_or_else(|err| panic!("{err}"));
    let began = std::time::Instant::now();
    while !made() {
        assert!(began.elapsed() < Duration::from_secs(10), "no index was made on commit");
        std::thread::sleep(Duration::from_millis(50));
    }

    let text = |value: &str| moqui_lib::object::Value::string(value);
    let parameters = |fields: &str| {
        let fields = moqui_lib::json::from_json(&serde_json::from_str(fields).unwrap());
        let entries = [
            ("testId".to_string(), text("JS1")),
            ("customFields".to_string(), fields),
        ];
        entries.into_iter().collect::<std::collections::BTreeMap<_, _>>()
    };
    let bulk = |severity: &str| {
        let entries = [
            ("testId", "*"),
            ("testMedium", "bulk"),
            ("customFields.severity", severity),
        ];
        let entries = entries.map(|(name, value)| (name.to_string(), text(value)));
        facade
            .rest("delete", checks::CUSTOM, &entries.into_iter().collect())
            .unwrap();
        let find = facade.find(checks::CUSTOM).unwrap();
        find.eq("testMedium", text("bulk")).count().unwrap()
    };
    assert_eq!((bulk("none"), bulk("high")), (1, 0));
    let rest = |verb: &str, fields: &str| facade.rest(verb, checks::CUSTOM, &parameters(fields));
    rest("update", r#"{"severity": "low", "note": null}"#).unwrap();
    assert!(rest("update", r#"{"a.b": "low"}"#).is_err());
    let undefined = rest("update", r#"{"severity": "high", "other": "x"}"#).unwrap_err();
    assert!(undefined.to_string().contains("no custom field other"), "{undefined}");
    let stored = facade
        .find(checks::CUSTOM)
        .unwrap()
        .eq("testId", text("JS1"))
        .one()
        .unwrap()
        .unwrap();
    let stored = moqui_lib::json::to_json(stored.get("customFields").unwrap());
    assert_eq!(stored["severity"], "low");
    assert_eq!(stored["weight"], "7.1");
    assert!(stored.get("note").is_none(), "{stored}");
}

/// The guide's service that changes an index, and the call that has it run once the caller's transaction is over.
#[cfg(all(unix, feature = "embedded-postgres"))]
const INDEX_SERVICE: &str = r#"<services>
    <service verb="index" noun="Field" transaction="ignore" authenticate="anonymous-all">
        <in-parameters><parameter name="fieldName" required="true"/></in-parameters>
        <actions><script>
            if (!ec.entity.addJsonKeyIndex("moqui.test.TestCustom", fieldName)) ec.logger.warn("No index on " + fieldName)
        </script></actions>
    </service>
</services>"#;

#[cfg(all(unix, feature = "embedded-postgres"))]
const INDEX_ON_COMMIT: &str = r#"(() => {
    let refused = null
    ec.transaction.runUseOrBegin(null, "index", () => {
        ec.entity.find("moqui.test.TestCustom").list()
        try { ec.entity.addJsonKeyIndex("moqui.test.TestCustom", "customFields.oncommit") } catch (e) { refused = String(e) }
        ec.service.special().name("jsonfields.Fields.index#Field").parameters({fieldName: "customFields.oncommit"}).registerOnCommit()
    })
    if (!refused || !refused.includes("a transaction open")) throw new Error("in a transaction: " + refused)
    if (ec.message.hasError()) throw new Error(ec.message.errorsString)
})()"#;

/// What a map has that is no condition never widens a bulk change: a value for the json field itself is refused where
/// the caller wrote the map, for a read too; a name the entity does not have, or a value the context or a request put in
/// the input, by the bulk change alone.
#[cfg(all(unix, feature = "embedded-postgres"))]
const BULK: &str = r#"(() => {
    const ENTITY = "moqui.test.TestCustom";
    const LOW = {severity: "low"};
    const map = () => ({testMedium: "bulk", customFields: LOW});
    const find = () => ec.entity.find(ENTITY);
    const rows = () => find().condition("testMedium", "bulk").orderBy("testId").list();
    for (const [testId, severity] of [["BK1", "low"], ["BK2", "high"], ["BK3", "high"]]) {
        ec.entity.makeValue(ENTITY).setAll({testId, testMedium: "bulk", customFields: {severity}}).create();
    }
    const count = find().count();
    const changes = {
        deleteAll: (made) => made.deleteAll(),
        updateAll: (made) => made.updateAll({testMedium: "changed"}),
        purge: (made) => made.purge()
    };
    const refused = (what, body, ...names) => {
        let error = null;
        try { body(); } catch (e) { error = String(e); }
        if (!error || !names.every((name) => error.includes(name))) throw new Error(`${what}: ${error}`);
    };
    const eachChange = (makes, ...names) => {
        for (const [from, make] of Object.entries(makes)) {
            for (const [change, run] of Object.entries(changes)) refused(`${change} by ${from}`, () => run(make()), ...names);
        }
    };
    const wildcard = (parameters) => {
        ec.service.sync().name(`delete#${ENTITY}`).parameters({testId: "*", ...parameters}).call();
        const errors = ec.message.errorsString;
        ec.message.clearErrors();
        if (errors) throw new Error(errors);
    };
    const factory = ec.entity.conditionFactory;

    // names the entity does not have, a name that is no key of the json field among them
    const mistyped = {testMedium: "bulk", testMedum: "bulk", "customFields.no-key": "x"};
    eachChange({
        "a mistyped map": () => find().condition(mistyped),
        "a mistyped map, then a field": () => find().condition(mistyped).condition("testMedium", "bulk"),
        "a condition of a mistyped map": () => find().condition(factory.makeCondition({testMedum: "x", "customFields.no-key": 1}, "equals", "and"))
    }, ENTITY, "testMedum", "customFields.no-key");
    for (const [change, run] of Object.entries(changes)) {
        let error = "";
        try { run(find().condition(factory.makeCondition({testMedum: "x"})).condition("testMedium", "bulk").condition(factory.makeCondition({testMedum: "y"}))); } catch (e) { error = String(e); }
        if (error.split("testMedum").length !== 2) throw new Error(`${change} names a field once: ${error}`);
    }
    eachChange({"a view's map": () => ec.entity.find("moqui.test.TestCustomView").condition({testMedum: "bulk"})}, "testMedum");
    // a list names no field: no find takes one, a read neither
    const list = [{testMedium: "bulk"}];
    eachChange({"a list": () => find().condition(list)}, "makeCondition(list)");
    refused("a read by a list", () => find().condition(list).list(), "makeCondition(list)");
    refused("a having list", () => ec.entity.find("moqui.test.TestCustomCount").havingCondition(list), "makeCondition(list)");
    if (find().condition(mistyped).count() !== 3 || find().condition(mistyped).list().length !== 3 || !find().condition(mistyped).one()) {
        throw new Error("a read drops the names");
    }
    refused("delete# by a mistyped name", () => wildcard({testMedum: "bulk"}), "testMedum");
    // the context and a request's input have names of their own: refused only when nothing of them is a condition
    ec.context.testMedum = "bulk";
    delete ec.context.customFields;
    delete ec.context.testMedium;
    eachChange({
        "an empty context": () => find().condition(ec.context),
        "a search form": () => find().searchFormMap({testMedum: "bulk", pageIndex: 0}, null, "", "", false)
    }, ENTITY, "every row");
    if (find().condition(ec.context).count() !== count) throw new Error("a read by a context with none of the fields");
    if (rows().length !== 3 || find().count() !== count) throw new Error(`${rows().length} rows, ${find().count()} of ${count}`);

    ec.context.testMedium = "bulk";
    if (find().condition(ec.context).updateAll({customFields: {seen: "Y"}}) !== 3) throw new Error("updateAll by the context");
    ec.context.customFields = LOW;
    const makes = {
        map: () => find().condition(map()),
        "the field alone in a map": () => find().condition({customFields: LOW}),
        context: () => find().condition(ec.context),
        "a field's value": () => find().condition("customFields", LOW),
        "a condition of a map": () => find().condition(factory.makeCondition(map(), "equals", "and")),
        "a list of maps": () => find().condition(factory.makeCondition([map()], "and", "equals", "and")),
        "a search form": () => find().searchFormMap({testMedium: "bulk", customFields: LOW}, null, "", "", false),
        "a search form's defaults": () => find().searchFormMap({}, map(), "", "", false)
    };
    const byKey = "customFields.severity";
    eachChange(makes, byKey);
    for (const read of ["list", "one", "count"]) refused(`${read} by map`, () => makes.map()[read](), byKey);
    refused("one by an auto-field-map", () => ec.entity.findOneXml(ENTITY, 0, map(), null, null), byKey);
    if (makes["a search form"]().count() !== 3 || makes.context().count() !== 3) throw new Error("a read by the context goes on");
    refused("delete# with a wildcard", () => wildcard(map()), byKey);
    if (rows().length !== 3 || find().count() !== count) throw new Error(`${rows().length} rows, ${find().count()} of ${count}`);
    // by a key each takes its own row
    const low = () => find().condition({testMedium: "bulk", "customFields.severity": "low"});
    if (low().updateAll({customFields: {severity: "less"}}) !== 1) throw new Error("updateAll by a key");
    if (find().condition({testMedium: "bulk", "customFields.severity": "less"}).deleteAll() !== 1) throw new Error("deleteAll by a key");
    if (rows().length !== 2) throw new Error(`${rows().length} rows left`);
    // and so does an entity-auto delete with a wildcard, which refuses a name that is no key
    rows()[1].set("customFields", {severity: "gone"}).update();
    refused("delete# by no key", () => wildcard({testMedium: "bulk", "customFields.no-key": "gone"}), "no-key");
    wildcard({testMedium: "bulk", "customFields.severity": "gone"});
    if (rows().length !== 1) throw new Error(`${rows().length} rows left by delete#`);

    // a map is a condition on a view's aggregates too
    rows()[0].set("customFields", {severity: "having", weight: "123.25"}).update();
    const totals = (having) => ec.entity.find("moqui.test.TestCustomCount").havingCondition(having).list().map((row) => row.severity).join();
    for (const having of [{weightTotal: 123.25, notAField: 1}, new Map([["weightTotal", 123.25]]), factory.makeCondition("weightTotal", "equals", 123.25)]) {
        if (totals(having) !== "having") throw new Error(`havingCondition by a map: ${totals(having)}`);
    }
    if (totals(null).split(",").length < 2) throw new Error("no havingCondition");
    rows()[0].set("customFields", {severity: "high", weight: null}).update();
})()"#;

#[cfg(all(unix, feature = "embedded-postgres"))]
const SCRIPT: &str = r#"(() => {
    const ENTITY = "moqui.test.TestCustom";
    const text = (map) => JSON.stringify(Object.fromEntries(Object.entries(map || {}).sort(([a], [b]) => a < b ? -1 : 1)));
    const same = (got, expected, what) => {
        if (text(got) !== text(expected)) throw new Error(`${what}: ${text(got)}, not ${text(expected)}`);
    };
    const equal = (got, expected, what) => {
        if (String(got) !== String(expected)) throw new Error(`${what}: ${got}, not ${expected}`);
    };
    const read = () => ec.entity.find(ENTITY).condition("testId", "JS1").one();
    const js = () => ec.entity.find(ENTITY).condition("testId", "like", "JS%");
    const ids = (find) => find.orderBy("testId").list().map((row) => row.testId).join(" ");

    // the value as a map, a decimal in its one form, no null keys
    ec.entity.makeValue(ENTITY).setAll({testId: "JS1", customFields: {severity: "high", weight: toDecimal("2.50"), tags: ["a", "b"], gone: null}}).create();
    ec.entity.makeValue(ENTITY).setAll({testId: "JS2", customFields: {severity: "low", weight: "10"}}).create();
    ec.entity.makeValue(ENTITY).setAll({testId: "JS3"}).create();
    same(read().customFields, {severity: "high", weight: "2.5", tags: ["a", "b"]}, "created");

    // a find names a key the same way in each of its forms
    equal(ids(js().condition("customFields.severity", "high")), "JS1", "condition");
    equal(ids(js().condition({"customFields.severity": "low", notAField: "x"})), "JS2", "map condition");
    equal(ids(js().condition("customFields.weight:number-decimal", "greater", 9)), "JS2", "typed condition");
    equal(ids(js().condition(ec.entity.conditionFactory.makeCondition("customFields.severity", "is-null", null))), "JS3", "null");
    equal(js().orderBy("-customFields.weight:number-decimal").list().map((row) => row.testId).join(" "), "JS2 JS1 JS3", "order");
    const selected = js().selectFields("testId,customFields.weight:number-decimal").orderBy("testId").list();
    equal(selected[0].get("customFields.weight"), "2.5", "selected key");
    equal(ids(js().searchFormMap({"customFields.weight:number-decimal_from": "3"})), "JS2", "search form");
    // a name that is no key is left out as any unknown name of a map is, and refused as a condition of its own
    equal(ids(js().condition({"customFields.a' OR 1=1 --": "x", "customFields.severity": "low"})), "JS2", "no key in a map");
    let refused = false;
    try { js().condition("customFields.a' OR 1=1 --", "x").list(); } catch (e) { refused = true; }
    equal(refused, true, "a hostile key");
    // the field itself is null or not, and nothing else
    equal(ids(js().condition({customFields: null, testId: "JS3"})), "JS3", "no custom fields, in a map");

    // a key named with its type is stored in the type's one form, a script's date-time among them
    const now = ec.user.nowTimestamp;
    ec.entity.makeValue(ENTITY).setAll({testId: "TS1", customFields: {"seen:date-time": now, "weight:number-decimal": "2.50"}}).create();
    const seen = (value) => ec.entity.find(ENTITY).condition("customFields.seen:date-time", value).list().length;
    equal(seen(now), 1, "found by its date-time");
    equal(/^\d{4}-\d\d-\d\dT[\d:.]+Z$/.test(ec.entity.find(ENTITY).condition("testId", "TS1").one().customFields.seen), true, "stored date-time");
    equal(ec.entity.find(ENTITY).condition("customFields.weight:number-decimal", "2.5").condition("testId", "TS1").list().length, 1, "typed decimal");
    refused = false;
    try { ec.entity.makeValue(ENTITY).setAll({testId: "TS1", customFields: {"weight:number-decimal": "much"}}).update(); } catch (e) { refused = String(e).includes("weight"); }
    equal(refused, true, "a value not of its type");

    // the record of the context's names, one of them the field as a service's parameters have it
    ec.context.testMedium = "found";
    ec.context.customFields = {severity: "not compared"};
    ec.entity.makeValue(ENTITY).setAll({testId: "TS2", testMedium: "found", customFields: {severity: "high", note: "kept"}}).create();
    equal(ec.entity.findOneXml(ENTITY, 0, ec.context, null, null).testId, "TS2", "found by the context's names");
    equal(ec.entity.find(ENTITY).condition(ec.context).one().testId, "TS2", "and by a condition of them");
    // a rule run before the write sets keys of the value: the others stay, on a value read and on one made
    const ruled = () => ec.entity.find(ENTITY).condition("testId", "TS2").one();
    ruled().set("testMedium", "ruled").update();
    same(ruled().customFields, {weight: "7.5", note: "kept", ruled: "Y"}, "ruled");
    ec.entity.makeValue(ENTITY).setAll({testId: "TS2", testMedium: "ruled", customFields: {severity: "low", note: null, weight: "1"}}).update();
    same(ruled().customFields, {weight: "7.5", ruled: "Y"}, "ruled over what is written");

    // a data document names a key as a field path's last part, with its type or not, and is fed when the field changes
    const make = (name, values) => ec.entity.makeValue(name).setAll(values).create();
    make("moqui.entity.document.DataDocument", {dataDocumentId: "TestCustomDoc", primaryEntityName: ENTITY});
    [["testId", null], ["customFields.weight:number-decimal", "weightKg"], ["customFields.ruled", null]].forEach(([fieldPath, fieldNameAlias], at) =>
        make("moqui.entity.document.DataDocumentField", {dataDocumentId: "TestCustomDoc", fieldSeqId: `0${at}`, fieldPath, fieldNameAlias}));
    make("moqui.entity.document.DataDocumentCondition", {dataDocumentId: "TestCustomDoc", conditionSeqId: "01", fieldNameAlias: "ruled", fieldValue: "Y"});
    const documents = ec.entity.getDataDocuments("TestCustomDoc", null, null, null);
    equal(documents.map((doc) => `${doc.testId} ${doc.weightKg} ${doc.ruled}`).join(), "TS2 7.5 Y", "document");
    make("moqui.entity.feed.DataFeed", {dataFeedId: "TestCustomFeed", dataFeedTypeEnumId: "DTFDTP_RT_PUSH"});
    make("moqui.entity.feed.DataFeedDocument", {dataFeedId: "TestCustomFeed", dataDocumentId: "TestCustomDoc"});
    const fed = () => ec.entity.find("moqui.entity.feed.DataFeedPending").condition("primaryKey", "TS2").count();
    // the first write reads the feeds, and is fed whatever it changes
    const feeds = [{testMedium: "first"}, {testMedium: "other"}, {customFields: {weight: "8"}}].map((fields) => {
        const before = fed();
        ruled().setAll(fields).update();
        return fed() - before;
    });
    equal(feeds.slice(1).join(), "0,1", "fed by a key, not by a field that is not in the document");

    // its own id set again with the fields to change, as a form's or a service's parameters have it, leaves another's
    // change of the record as it is
    const one = () => ec.entity.find(ENTITY).condition("testId", "TS3").one();
    const again = {
        setAll: (value, fields) => value.setAll(fields).update(),
        setFields: (value, fields) => value.setFields(fields, true, null, null).update(),
        createOrUpdate: (value, fields) => value.setAll(fields).createOrUpdate()
    };
    for (const [how, write] of Object.entries(again)) {
        make(ENTITY, {testId: "TS3", customFields: {a: "1", b: "2", gone: "x"}});
        const ours = one();
        one().set("customFields", {a: "9", gone: null, c: "new"}).update();
        write(ours, {testId: "TS3", customFields: {b: "3"}});
        same(one().customFields, {a: "9", b: "3", c: "new"}, `${how} with its own id`);
        one().delete();
    }

    // each write merges
    const value = read();
    value.customFields = {severity: null, note: "said"};
    value.update();
    same(value.customFields, {weight: "2.5", tags: ["a", "b"], note: "said"}, "the value after its update");
    same(read().customFields, {weight: "2.5", tags: ["a", "b"], note: "said"}, "updated");
    ec.service.sync().name(`update#${ENTITY}`).parameters({testId: "JS1", customFields: {done: "Y"}}).call();
    ec.service.sync().name(`store#${ENTITY}`).parameters({testId: "JS1", customFields: {tags: null}}).call();
    same(read().customFields, {weight: "2.5", note: "said", done: "Y"}, "entity-auto services");
    ec.entity.find(ENTITY).condition("testId", "JS1").updateAll({customFields: {done: null, "size:number-integer": "4"}});
    same(read().customFields, {weight: "2.5", note: "said", size: 4}, "updateAll");
    ec.service.sync().name(`update#${ENTITY}`).parameters({testId: "JS1", customFields: {"size:number-integer": null, "weight:number-decimal": "2.500"}}).call();
    same(read().customFields, {weight: "2.5", note: "said"}, "typed keys through a service");
    const changes = ec.entity.find("moqui.entity.EntityAuditLog").condition("pkPrimaryValue", "JS1")
        .condition("changedFieldName", "like", "customFields.%").orderBy("auditHistorySeqId").list()
        .map((row) => `${row.changedFieldName.substring(13)}=${row.oldValueText || ""}>${row.newValueText || ""}`);
    equal(changes.filter((change) => !/^((severity|weight|tags)=>|size=)/.test(change)).sort().join(" "),
        'done=>Y done=Y> note=>said severity=high> tags=["a","b"]>', "audit log");

    // data written out and loaded again, in each form
    for (const type of ["XML", "JSON", "CSV"]) {
        const data = ec.entity.makeDataWriter().fileType(type).entityName(ENTITY).filterMap({testId: "JS1"}).text();
        read().delete();
        const loader = ec.entity.makeDataLoader();
        (type === "XML" ? loader.xmlText(data) : type === "JSON" ? loader.jsonText(data) : loader.csvText(data)).load();
        same(read() && read().customFields, {weight: "2.5", note: "said"}, `${type} ${data}`);
    }
    // a load changes the keys it has
    ec.entity.makeDataLoader().jsonText(JSON.stringify([{_entity: ENTITY, testId: "JS1", customFields: {note: "loaded"}}])).load();
    same(read().customFields, {weight: "2.5", note: "loaded"}, "loaded");
    const load = (fields) => ec.entity.makeDataLoader().jsonText(`[{"_entity": "${ENTITY}", "testId": "JS1", "customFields": ${fields}}]`).load();
    load('{"note": null, "weight:number-decimal": "7.10", "size": 0.1234567890123456789012345678}');
    same(read().customFields, {weight: "7.1", size: "0.1234567890123456789012345678"}, "loaded with a type and a removal");
    // a number is not rounded by a load: one with more digits than are kept is refused
    try { load('{"size": 1e-40}'); } catch (e) { /* a load logs the record or fails */ }
    ec.message.clearErrors();
    same(read().customFields, {weight: "7.1", size: "0.1234567890123456789012345678"}, "a load of too many digits");
    load('{"size": null, "note": "loaded"}');

    equal(ec.entity.addJsonKeyIndex(ENTITY, "customFields.note"), true, "index made");
    equal(ec.entity.dropJsonKeyIndex(ENTITY, "customFields.note"), true, "index dropped");
})()"#;

/// The lookup of an ETL mapping by a key of a json field, and one whose result is a key, with a type or none.
#[cfg(all(unix, feature = "embedded-postgres"))]
fn an_etl_lookup_answers_one_key(facade: &EntityFacade) {
    use moqui_lib::object::{to_plain_string, Value};
    use moqui_tools::etl::{Mapping, MappingTransformer};
    let mut record = facade.make_value(checks::CUSTOM).unwrap();
    record.set("testId", Value::string("LOOKED"));
    let values = serde_json::json!({"note": "looked up", "weight": "2.5"});
    record.set("customFields", moqui_lib::json::from_json(&values));
    record.create(facade).unwrap();
    for (by, value, result, found) in [
        ("testId", "LOOKED", "customFields.note", "looked up"),
        ("testId", "LOOKED", "customFields.weight:number-decimal", "2.5"),
        ("customFields.note", "looked up", "testId", "LOOKED"),
    ] {
        let field = serde_json::json!({"targetField": "testMedium", "sourceColumn": "from",
            "lookupEntityName": checks::CUSTOM, "lookupMatchField": by, "lookupResultField": result});
        let mapping = serde_json::json!({"sourceTypeEnumId": "EtlsFile", "sourceLocation": "runtime://import/x.csv",
            "targetTypeEnumId": "EtltEntity", "targetName": checks::CUSTOM, "fields": [field]});
        let Value::Map(mapping) = moqui_lib::json::from_json(&mapping) else {
            unreachable!()
        };
        let mapping = Mapping::from_map(&mapping).unwrap();
        let transformer = MappingTransformer::new(facade, &mapping, Default::default(), Default::default());
        let row = [("from".to_string(), Value::string(value))].into_iter().collect();
        let row = transformer.transform_row(&row).unwrap();
        assert_eq!(
            row.get("testMedium").map(to_plain_string).as_deref(),
            Some(found),
            "{result} by {by}"
        );
    }
}

/// The index of a key that a failed build left invalid is made again by the next add.
#[cfg(all(unix, feature = "embedded-postgres"))]
fn an_invalid_index_is_made_again(facade: &EntityFacade, cluster: &moqui_host::db::embedded::EmbeddedCluster) {
    // only the superuser writes the catalog by hand
    let (user, password) = cluster.superuser();
    let mut conn = moqui_host::db::postgres::PostgresDriver::unix_socket(user, "moqui", cluster.data_dir())
        .password(password)
        .connect()
        .unwrap();
    let mut valid = |sql: &str| {
        let rows = conn.query(sql, &[]).unwrap();
        moqui_lib::object::to_plain_string(&rows[0].columns[0].1)
    };
    let key = "customFields.broken";
    assert!(facade.add_json_key_index(checks::CUSTOM, key).unwrap());
    let index = "WHERE indexrelid = (SELECT oid FROM pg_class WHERE relname LIKE 'jk_broken%')";
    let broken = format!("UPDATE pg_index SET indisvalid = false {index} RETURNING indisvalid::text AS valid");
    assert_eq!(valid(&broken), "false");
    assert!(facade.add_json_key_index(checks::CUSTOM, key).unwrap());
    assert_eq!(
        valid(&format!("SELECT indisvalid::text AS valid FROM pg_index {index}")),
        "true"
    );
}

/// With a table of some size, an equality is read from the field's GIN index, and a range and an order from the key's.
#[cfg(all(unix, feature = "embedded-postgres"))]
fn plans_use_the_indexes(facade: &EntityFacade, driver: &Arc<dyn DbDriver>) {
    use moqui_core::entity::Condition;
    use moqui_db::sql::{select, LimitOffset, OrderBy};
    use moqui_lib::object::Value;

    let mut conn = driver.connect().unwrap();
    conn.execute(
        "INSERT INTO test_custom (test_id, custom_fields) SELECT 'P' || n, CASE WHEN n % 4 = 0 THEN \
         jsonb_build_object('weight', (n / 10.0)::text, 'severity', 's' || (n % 500), 'tags', \
         jsonb_build_array('t' || (n % 300), 'all')) END FROM generate_series(1, 20000) AS n",
        &[],
    )
    .unwrap();
    let (weight, severity) = ("customFields.weight:number-decimal", "customFields.severity");
    for key in [weight, severity] {
        assert!(facade.add_json_key_index(checks::CUSTOM, key).unwrap());
    }
    // the vacuum also moves the rows of the GIN index out of its list of pending ones
    conn.execute("VACUUM ANALYZE test_custom", &[]).unwrap();
    let mut plan = |condition: Option<Condition>, order: &[OrderBy], limit: Option<i64>| {
        let statement = facade
            .with_entity(checks::CUSTOM, |entity, dialect, _| {
                select(
                    entity,
                    dialect,
                    &[],
                    condition.as_ref(),
                    order,
                    LimitOffset { limit, offset: None },
                )
            })
            .unwrap();
        let rows = conn
            .query(&format!("EXPLAIN {}", statement.sql), &statement.params)
            .unwrap();
        let plan: Vec<String> = rows
            .iter()
            .map(|row| moqui_lib::object::to_plain_string(&row.columns[0].1))
            .collect();
        let plan = plan.join("\n");
        eprintln!("{}\n{plan}\n", statement.sql);
        plan
    };
    let equality = plan(
        Some(Condition::equals("customFields.severity", Value::string("s4"))),
        &[],
        None,
    );
    assert!(equality.contains("cf_test_custom"), "{equality}");
    let any = Condition::is_in("customFields.tags", vec![Value::string("t4"), Value::string("t8")]);
    let any = plan(Some(any), &[], None);
    assert!(any.contains("cf_test_custom"), "{any}");
    let low = moqui_lib::object::basic_convert(&Value::string("1990.5"), "BigDecimal").value;
    let range = plan(Some(Condition::greater_equal(weight, low)), &[], None);
    assert!(range.contains("jk_weight"), "{range}");
    let ordered = plan(None, &[OrderBy::asc(weight)], Some(20));
    assert!(ordered.contains("jk_weight"), "{ordered}");
    // a text's order goes on to the whole text, and a range of one past the index's characters too
    let ordered = plan(None, &[OrderBy::asc(severity)], Some(20));
    assert!(ordered.contains("jk_severity"), "{ordered}");
    let long = Value::string("s499".repeat(80));
    let range = plan(Some(Condition::greater(severity, long)), &[], None);
    assert!(range.contains("jk_severity"), "{range}");
}

/// On the server `MOQUI_TEST_MYSQL` names, as the dialect `MOQUI_TEST_MYSQL_DIALECT` (`mysql8`; `mysql` for MariaDB and
/// MySQL 5.7).
#[cfg(feature = "mysql")]
#[test]
#[ignore = "needs a MySQL or MariaDB server: MOQUI_TEST_MYSQL=user:pass@host:port/database"]
fn json_fields_on_mysql() {
    use moqui_host::db::entity_facade::open_entity_facade_dialect;

    let _lock = crate::common::shared();
    let spec = std::env::var("MOQUI_TEST_MYSQL").expect("MOQUI_TEST_MYSQL=user:pass@host:port/database");
    let dialect = std::env::var("MOQUI_TEST_MYSQL_DIALECT").unwrap_or_else(|_| "mysql8".to_string());
    let (userinfo, rest) = spec.trim().rsplit_once('@').expect("user:pass@host:port/database");
    let (user, password) = userinfo.split_once(':').expect("user:pass");
    let (hostport, database) = rest.split_once('/').expect("host:port/database");
    let (host, port) = hostport.rsplit_once(':').expect("host:port");
    let driver = moqui_host::db::mysql::MysqlDriver::new(
        host.to_string(),
        port.parse().expect("a port number"),
        user.to_string(),
        password.to_string(),
        database.to_string(),
        false,
    )
    // the conf's isolation level, as the server's pool sets it
    .isolation(Some("READ COMMITTED"));
    let mut conn = driver.connect_mysql().expect("MySQL rejected the connection");
    for table in [
        "TEST_CUSTOM",
        "TEST_CUSTOM_LOCKED",
        "ENTITY_AUDIT_LOG",
        "SEQUENCE_VALUE_ITEM",
        "CUSTOM_FIELD_OPTION",
        "CUSTOM_FIELD_SCREEN",
        "CUSTOM_FIELD_RECORD_TYPE",
        "CUSTOM_FIELD_USER_GROUP",
        "CUSTOM_FIELD",
    ] {
        moqui_core::driver::DbConnection::execute(&mut conn, &format!("DROP TABLE IF EXISTS `{table}`"), &[]).unwrap();
    }
    let driver: Arc<dyn DbDriver> = Arc::new(driver);
    let facade = open_entity_facade_dialect(&framework(), Arc::clone(&driver), pool(), &dialect).unwrap();
    let ready = "SELECT COUNT(*) AS indexes FROM information_schema.statistics WHERE table_schema = DATABASE() AND \
                 table_name = 'TEST_CUSTOM' AND index_name LIKE ?";
    check_all(&facade, &driver, ready);
    // longer than one lock wait of the change
    checks::check_index_wait(&facade, Duration::from_secs(6));
}
