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

fn check_all(facade: &EntityFacade) {
    facade.check_tables(&checks::ENTITIES).unwrap();
    checks::check_finds(facade);
    checks::check_hostile_names(facade);
    checks::check_key_indexes(facade);
    checks::check_writes(facade);
    checks::check_concurrent_writes(facade);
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
    check_all(&facade);
    plans_use_the_indexes(&facade, &driver);
    scripts_services_and_data_files(&facade, &dir);
    drop(facade);
    drop(cluster);
}

/// What scripts, entity-auto services, the entity REST calls and data files do with a json field.
#[cfg(all(unix, feature = "embedded-postgres"))]
fn scripts_services_and_data_files(facade: &EntityFacade, dir: &std::path::Path) {
    let security = [
        "moqui.security.ArtifactTarpit",
        "moqui.security.ArtifactAuthz",
        "moqui.security.ArtifactGroupMember",
    ];
    facade.check_tables(&security).unwrap();
    let runtime = dir.join("runtime");
    std::fs::create_dir_all(&runtime).unwrap();
    let factory = moqui_core::context::ExecutionContextFactory::boot_with_framework(&runtime, framework()).unwrap();
    moqui_host::db::entity_facade::attach(&factory, facade.clone());
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    moqui_core::script::run_script(SCRIPT).unwrap_or_else(|err| panic!("{err}"));

    let text = |value: &str| moqui_lib::object::Value::string(value);
    let parameters = |fields: &str| {
        let fields = moqui_lib::json::from_json(&serde_json::from_str(fields).unwrap());
        let entries = [
            ("testId".to_string(), text("JS1")),
            ("customFields".to_string(), fields),
        ];
        entries.into_iter().collect::<std::collections::BTreeMap<_, _>>()
    };
    let rest = |verb: &str, fields: &str| facade.rest(verb, checks::CUSTOM, &parameters(fields));
    rest("update", r#"{"severity": "low", "note": null}"#).unwrap();
    assert!(rest("update", r#"{"a.b": "low"}"#).is_err());
    let stored = facade
        .find(checks::CUSTOM)
        .unwrap()
        .eq("testId", text("JS1"))
        .one()
        .unwrap()
        .unwrap();
    let stored = moqui_lib::json::to_json(stored.get("customFields").unwrap());
    assert_eq!(stored["severity"], "low");
    assert_eq!(stored["weight"], "2.5");
    assert!(stored.get("note").is_none(), "{stored}");
}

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
    let refused = false;
    try { js().condition({"customFields.a' OR 1=1 --": "x"}).list(); } catch (e) { refused = true; }
    equal(refused, true, "a hostile key in a map");

    // each write merges
    const value = read();
    value.customFields = {severity: null, note: "said"};
    value.update();
    same(value.customFields, {weight: "2.5", tags: ["a", "b"], note: "said"}, "the value after its update");
    same(read().customFields, {weight: "2.5", tags: ["a", "b"], note: "said"}, "updated");
    ec.service.sync().name(`update#${ENTITY}`).parameters({testId: "JS1", customFields: {done: "Y"}}).call();
    ec.service.sync().name(`store#${ENTITY}`).parameters({testId: "JS1", customFields: {tags: null}}).call();
    same(read().customFields, {weight: "2.5", note: "said", done: "Y"}, "entity-auto services");
    ec.entity.find(ENTITY).condition("testId", "JS1").updateAll({customFields: {done: null}});
    same(read().customFields, {weight: "2.5", note: "said"}, "updateAll");
    const changes = ec.entity.find("moqui.entity.EntityAuditLog").condition("pkPrimaryValue", "JS1")
        .condition("changedFieldName", "like", "customFields.%").orderBy("auditHistorySeqId").list()
        .map((row) => `${row.changedFieldName.substring(13)}=${row.oldValueText || ""}>${row.newValueText || ""}`);
    equal(changes.filter((change) => !/^(severity|weight|tags)=>/.test(change)).sort().join(" "),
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

    equal(ec.entity.addJsonKeyIndex(ENTITY, "customFields.note"), true, "index made");
    equal(ec.entity.dropJsonKeyIndex(ENTITY, "customFields.note"), true, "index dropped");
})()"#;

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
    let weight = "customFields.weight:number-decimal";
    assert!(facade.add_json_key_index(checks::CUSTOM, weight).unwrap());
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
    ] {
        moqui_core::driver::DbConnection::execute(&mut conn, &format!("DROP TABLE IF EXISTS `{table}`"), &[]).unwrap();
    }
    let driver: Arc<dyn DbDriver> = Arc::new(driver);
    let facade = open_entity_facade_dialect(&framework(), driver, pool(), &dialect).unwrap();
    check_all(&facade);
}
