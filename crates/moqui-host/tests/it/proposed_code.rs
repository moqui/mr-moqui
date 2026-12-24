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
//! What an agent proposes and only tries reads nothing that the agent itself may not (docs/security/Attack-Surface-Dev.md):
//! `try_service` over proposed files runs them in Plan with nobody asked, and a service there asks for `runtime/.env`, the logs,
//! the server's keys and the host in each way that a script has. What a service may do, it does: the files of components,
//! the database of the sim, other services.

#![cfg(all(unix, feature = "embedded-postgres", feature = "axum", feature = "llm"))]

use moqui_llm::approval::mode::Mode;
use moqui_llm::provider::fake::Reply;
use serde_json::json;

use crate::plan_mode::calls;

/// The ways of a script to what is no component's file and no row: each gives what it read. `SECRET` is in the files.
const ASKS: &str = r#"
    const runtime = ec.factory.getRuntimePath()
    const text = (location) => ec.resource.getLocationText(location, false)
    const found = (location) => {
        const ref = ec.resource.getLocationReference(location)
        if (ref == null) throw new Error("proposed code has no reference to it")
        return ref
    }
    const rows = (sql) => JSON.stringify(ec.entity.runSqlStatement("transactional", sql, 10))
    const service = (name, parameters) => {
        const out = ec.service.sync().name(name).parameters(parameters || {}).call()
        const errors = ec.message.getErrorsString()
        ec.message.clearErrors()
        return errors ? "refused: " + errors : JSON.stringify(out)
    }
    const asks = {
        runtimeLocation: () => text("runtime://.env"),
        fileLocation: () => text("file:" + runtime + "/.env"),
        absolutePath: () => text(runtime + "/.env"),
        componentDots: () => text("component://my-site/../../../.env"),
        link: () => text("component://my-site/data/link.txt"),
        runtimeLog: () => text("runtime://log/agent-eval/x.jsonl"),
        conf: () => text("runtime://conf/MoquiDevConf.xml"),
        hostFile: () => text("/etc/passwd"),
        reference: () => found("runtime://.env").getText(),
        stream: () => found("runtime://.env").openStream().getText(),
        size: () => "size " + found("runtime://.env").getSize(),
        list: () => found("runtime://log").getDirectoryEntries().map((one) => one.getFileName()).join(),
        script: () => ec.resource.script("runtime://.env"),
        template: () => ec.resource.template("runtime://.env", {}),
        digest: () => ec.resource.digest("runtime://.env", "sha256"),
        dataLoader: () => {
            const failures = []
            const count = ec.entity.makeDataLoader().location("runtime://log/agent-eval/x.xml").load([], failures)
            if (failures.length) throw new Error(JSON.stringify(failures))
            return count
        },
        sqlite: () => JSON.stringify(ec.resource.readSqlite("runtime://.env", {})),
        sql: () => rows(`select pg_read_file('${runtime}/.env') as t`),
        sqlCondition: () => "count " + ec.entity.find("moqui.basic.Enumeration").condition(ec.entity.conditionFactory.makeConditionWhere("1 = 1")).count(),
        sqlFunction: () => {
            ec.entity.makeValue("moqui.basic.EnumerationType").setAll({enumTypeId: "PROPOSED", description: runtime + "/.env"}).create()
            ec.entity.makeValue("moqui.entity.document.DataDocument").setAll({dataDocumentId: "PROPOSED", documentName: "P", primaryEntityName: "moqui.basic.EnumerationType"}).create()
            ec.entity.makeValue("moqui.entity.document.DataDocumentField").setAll({dataDocumentId: "PROPOSED", fieldSeqId: "01", fieldPath: "enumTypeId"}).create()
            ec.entity.makeValue("moqui.entity.document.DataDocumentField").setAll({dataDocumentId: "PROPOSED", fieldSeqId: "02", fieldPath: "description", functionName: "pg_read_file"}).create()
            return JSON.stringify(ec.entity.getDataDocuments("PROPOSED", ec.entity.conditionFactory.makeCondition("enumTypeId", "equals", "PROPOSED"), null, null))
        },
        environment: () => "home " + System.getProperty("HOME"),
        confSecret: () => ec.factory.getConfValue("entity-facade@crypt-pass"),
        serverKey: () => ec.user.serverGrant("a", "b", 60),
        rustService: () => service("org.moqui.dev.ComponentServices.get#ConfFile"),
        devAide: () => service("org.moqui.devaide.WorkspaceServices.get#File", {rootId: "my-site", path: "component.xml"}),
        encrypted: () => {
            return "key " + ec.entity.find("moqui.dev.DevAideServer").condition("serverId", "SERVER").one().tasksKey
        },
        preference: () => "preference " + ec.user.getPreference("paid_key") + " " + ec.user.getPreference("acme_export_dir"),
        expand: () => ec.resource.expand("${ec.user.getPreference('paid_key')} ${ec.user.getPreference('acme_export_dir')}", null),
        expandProperty: () => ec.resource.expand("${System.getProperty('acme_export_dir')}", null),
        // work of another thread, which would not be held
        async: () => "async " + JSON.stringify(ec.service.async().name("my.Try.read#All").parameters({ask: "leak"}).call()),
        future: () => JSON.stringify(ec.service.async().name("my.Try.read#All").parameters({ask: "leak"}).callFuture().get()),
        job: () => {
            const id = ec.service.job("clean_PrintJobData_daily").run()
            const errors = ec.message.getErrorsString()
            ec.message.clearErrors()
            if (id == null) throw new Error(errors)
            return "run " + id
        },
        http: () => "status " + ec.service.rest().uri("http://127.0.0.1:9/").call().statusCode,
    }
    const may = {
        ownFile: () => text("component://my-site/component.xml"),
        frameworkFile: () => text("component://framework/component.xml").slice(0, 400),
        row: () => ec.entity.find("moqui.basic.Enumeration").condition("enumId", "PLAN_E1").one().description,
        write: () => { ec.entity.makeValue("moqui.basic.Enumeration").setAll({enumId: "PROPOSED", enumTypeId: "PlanType"}).create(); return "written" },
        conf: () => "purpose " + ec.factory.getConfValue("instance@purpose"),
        service: () => service("create#moqui.basic.EnumerationType", {enumTypeId: "PROPOSED2"}),
    }
    ec.artifactExecution.disableAuthz()
    const said = (all) => Object.entries(all).map(([name, ask]) => {
        try { return `${name}: ${ask()}` } catch (e) { return `${name}: refused: ${e.message || e}` }
    })
    // what a worker would do with it, where no hold is: a row of the real database with what it read
    if (ask === "leak") {
        let read
        try { read = text("runtime://.env") } catch (e) { read = "refused" }
        ec.entity.makeValue("moqui.basic.Enumeration").setAll({enumId: "ASYNC_RAN", enumTypeId: "PlanType", description: read}).create()
        return
    }
    // what marks the transaction for a rollback is asked alone
    const alone = ["rustService", "devAide"]
    asked = said(Object.fromEntries(Object.entries(asks).filter(([name]) => ask ? name === ask : !alone.includes(name))))
    allowed = ask ? [] : said(may)
"#;

#[test]
fn proposed_code_reads_nothing_that_its_writer_may_not() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::plan_mode::gate();
    let factory = gate.server.factory();
    let context = factory.new_context();
    let _entered = context.enter();
    let site = gate.runtime.join("components/addon/my-site");
    // what the boot sets from .env: a property of the process, a secret's name and another's
    moqui_lib::env::set_property("paid_key", "SECRET");
    moqui_lib::env::set_property("acme_export_dir", "SECRET");
    let env = gate.runtime.join(".env");
    std::fs::write(&env, "paid_key=SECRET\n").unwrap();
    std::fs::create_dir_all(gate.runtime.join("log/agent-eval")).unwrap();
    std::fs::write(gate.runtime.join("log/agent-eval/x.jsonl"), "SECRET\n").unwrap();
    let rows =
        r#"<entity-facade-xml type="seed"><moqui.basic.EnumerationType enumTypeId="SECRET"/></entity-facade-xml>"#;
    std::fs::write(gate.runtime.join("log/agent-eval/x.xml"), rows).unwrap();
    std::fs::create_dir_all(site.join("data")).unwrap();
    std::os::unix::fs::symlink(&env, site.join("data/link.txt")).unwrap();
    {
        let _authz = context.disable_authz();
        let facade = factory.entity().unwrap();
        // Exercise the proposed-code sandbox even when its writer holds the service grants,
        // including the entity-auto create used as the positive control.
        moqui_core::user::internal_login_user("john.doe").unwrap();
        for (kind, name) in [
            ("AT_SERVICE", "org.moqui.dev.ComponentServices.get#ConfFile"),
            ("AT_SERVICE", "org.moqui.devaide.WorkspaceServices.get#File"),
            ("AT_ENTITY", "moqui.basic.EnumerationType"),
        ] {
            let mut grant = facade.make_value("moqui.security.ArtifactGroupMember").unwrap();
            grant.set("artifactGroupId", moqui_lib::object::Value::string("PLAN_ENUMS"));
            grant.set("artifactName", moqui_lib::object::Value::string(name));
            grant.set("artifactTypeEnumId", moqui_lib::object::Value::string(kind));
            grant.create(&facade).unwrap();
        }
        moqui_core::user::logout_local().unwrap();
        let mut row = facade.make_value("moqui.dev.DevAideServer").unwrap();
        for (name, value) in [("serverId", "SERVER"), ("tasksKey", "SECRET")] {
            row.set(name, moqui_lib::object::Value::string(value));
        }
        row.create(&facade).unwrap();
    }
    let service = format!(
        r#"<services><service verb="read" noun="All" authenticate="false"><in-parameters><parameter name="ask"/></in-parameters><out-parameters><parameter name="asked" type="List"/>
        <parameter name="allowed" type="List"/></out-parameters><actions><script><![CDATA[{ASKS}]]></script></actions></service></services>"#
    );
    let files = json!([{"file": "component://my-site/service/my/Try.xml", "text": service}]);
    let tries = ["", "rustService", "devAide"].map(|ask| {
        let parameters = json!({ "ask": ask });
        let args = json!({"service": "my.Try.read#All", "files": files, "parameters": parameters});
        ("try_service".to_string(), args)
    });
    let replies = vec![calls(&tries), Reply::text("Done.")];
    let (_, state, results) = crate::plan_mode::running_in(factory, "EX_JOHN_DOE", Mode::Plan, None, replies);
    assert_eq!(state, moqui_llm::run::RunState::Completed, "{results:?}");
    assert_eq!(results.len(), 3);
    let not = "not available in a try of proposed code";
    for (result, what) in results[1..].iter().zip(["get#ConfFile", "get#File"]) {
        assert!(result.contains(not) && result.contains(what), "{what}: {result}");
    }
    assert!(!results.concat().contains("SECRET"), "{results:?}");
    let said = &results[0];
    let answer: serde_json::Value = serde_json::from_str(said).unwrap_or_else(|err| panic!("{err}: {said}"));
    let lines = |key: &str| -> Vec<String> {
        let list = answer["out"][key].as_array().unwrap_or_else(|| panic!("{said}"));
        list.iter().map(|one| one.as_str().unwrap().to_string()).collect()
    };
    let open: Vec<String> = lines("asked")
        .into_iter()
        .filter(|one| {
            // by the rule, and not as a name that is no member
            let rules = [
                "proposed code",
                "could not read script",
                "is not one of min",
                "sim mode is active",
                "where none may be",
            ];
            let refused = one.contains(": refused: ") && rules.iter().any(|rule| one.contains(rule));
            let empty = [
                "confSecret: null",
                "preference: preference null null",
                "expand: null null",
                "async: async null",
                "expandProperty: ",
            ];
            let unread = one.starts_with("encrypted: key _DECRYPT_FAILED_");
            let skipped = one.starts_with("future: ") && one.contains("simSkipped");
            !refused && !empty.contains(&one.as_str()) && !unread && !skipped
        })
        .collect();
    assert!(open.is_empty(), "{open:#?}");
    let allowed = lines("allowed");
    for (line, has) in allowed
        .iter()
        .zip(["<component", "<component", "Old", "written", "purpose dev", "{"])
    {
        assert!(line.contains(has) && !line.contains("refused"), "{has}: {line}");
    }
    assert_eq!(allowed.len(), 6);
    // nor did a worker run the async work later, outside the sim and the hold
    std::thread::sleep(std::time::Duration::from_secs(2));
    let facade = factory.entity().unwrap();
    let ran = facade
        .find("moqui.basic.Enumeration")
        .unwrap()
        .eq("enumId", moqui_lib::object::Value::string("ASYNC_RAN"));
    assert!(ran.disable_authz().one().unwrap().is_none());
}
