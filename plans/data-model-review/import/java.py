"""Build a private Java source in a disposable PostgreSQL container, from the workspace root."""

import csv
import hashlib
import json
import os
import secrets
import shutil
import subprocess
import sys
import time
from pathlib import Path

if len(sys.argv) != 2 or sys.argv[1] not in {"init", "seed", "query", "stop", "fixtures", "freeze", "inventory"}:
    sys.exit("Usage: java.py init|seed|fixtures|freeze|inventory|query|stop")

os.umask(0o077)
home = Path("target/data-model/java").resolve()
java = Path("../moqui").resolve()


def docker(*args, **kw):
    return subprocess.check_output(["docker", *args], text=True, **kw).strip()


if sys.argv[1] == "init":
    home.mkdir(parents=True)
    shutil.copy(java / "moqui.war", home)
    for d in [d.name for d in (java / "runtime").glob("*component")] + ["conf", "classes", "lib", "template"]:
        shutil.copytree(
            java / "runtime" / d,
            home / "runtime" / d,
            ignore=shutil.ignore_patterns(".git", "node_modules", "build", ".gradle", "logs", "db"),
        )
    os.environ["POSTGRES_PASSWORD"] = secrets.token_hex(20)
    cid = docker(
        "run",
        "--rm",
        "-d",
        "-p",
        "127.0.0.1::5432",
        "-e",
        "POSTGRES_PASSWORD",
        "-e",
        "POSTGRES_DB=moqui",
        "postgres:18",
    )
    (home / "container").write_text(cid)
    port = docker("port", cid, "5432/tcp").split(":")[-1]
    config = {
        "db_conf": "postgres",
        "host": "127.0.0.1",
        "database": "moqui",
        "port": port,
        "user": "postgres",
        "schema": "public",
        "password": os.environ["POSTGRES_PASSWORD"],
        "crypt_pass": secrets.token_hex(16),
    }
    (home / "config").write_text(json.dumps(config))
cid = (home / "container").read_text()
config = json.loads((home / "config").read_text())


def query(sql):
    return docker(
        "exec", "-i", cid, "psql", "-XqAt", "-v", "ON_ERROR_STOP=1", "-U", "postgres", "moqui", input=sql
    )


def load(name, *options):
    env = {k: v for k, v in os.environ.items() if k in ("PATH", "HOME", "JAVA_HOME", "LANG")}
    env.update({"entity_ds_" + k: v for k, v in config.items()})
    with (home / (name + ".log")).open("w") as log:
        subprocess.run(
            [
                "java",
                "-Xmx2g",
                "-Duser.timezone=UTC",
                "-Dmoqui.runtime=" + str(home / "runtime"),
                "-jar",
                "moqui.war",
                "load",
                *options,
                "no-run-es",
            ],
            cwd=home,
            env=env,
            stdout=log,
            stderr=subprocess.STDOUT,
            check=True,
        )


if sys.argv[1] == "seed":
    for attempt in range(60):
        status = subprocess.run(
            check=False,
            args=["docker", "exec", cid, "pg_isready", "-h", "127.0.0.1", "-U", "postgres", "-d", "moqui"],
            stdout=subprocess.DEVNULL,
        )
        if status.returncode == 0:
            break
        time.sleep(1)
    else:
        raise RuntimeError("Java source PostgreSQL did not become ready")
    load("seed", "types=seed,seed-initial,install")
    load("demo", "location=" + str(home / "runtime" / "component" / "example/data/ExampleZzzDemoData.xml"))
    assert query("select count(*) from user_group_member where user_group_id='EXAMPLE_VIEWER'") == "1"
elif sys.argv[1] == "query":
    print(query(sys.stdin.read()))
elif sys.argv[1] == "stop":
    docker("stop", cid)
elif sys.argv[1] == "fixtures":
    xml = home / "Proof.xml"
    xml.write_text("""<entity-facade-xml type="install">
    <moqui.security.UserGroup userGroupId="ProofGroup" description="Isolated snapshot group"/>
    <moqui.security.UserGroupMember userGroupId="ProofGroup" userId="ProofExternal" fromDate="1577836800000" thruDate="1609459200000"/>
    <moqui.security.UserGroupMember userGroupId="ProofGroup" userId="ProofExternal" fromDate="4102444800000"/>
    <moqui.security.UserGroupPermission userGroupId="ProofGroup" userPermissionId="PROOF_READ" fromDate="1577836800000"/>
    <moqui.security.UserGroupPermission userGroupId="ADMIN" userPermissionId="ADMIN_PASSWORD" fromDate="0"/>
    <moqui.security.UserAuthcFactor factorId="ProofFactor" userId="ProofExternal" factorTypeEnumId="UafEmail"
        factorOption="snapshot@example.invalid" fromDate="1577836800000" thruDate="1609459200000"/>
    <moqui.security.UserLoginHistory userId="ProofExternal" fromDate="1577836800000" passwordUsed="discard-this-test-value" successfulLogin="N"/>
</entity-facade-xml>""")
    load("fixture", "location=" + str(xml))
    assert (
        query(
            "select count(*) from user_authc_factor where factor_id='ProofFactor' and factor_option is not null and factor_option <> 'snapshot@example.invalid'"
        )
        == "1"
    )
    assert query("select count(*) from user_login_history where password_used is not null") == "1"
elif sys.argv[1] == "freeze":
    query("""BEGIN;
    INSERT INTO user_login_history(user_id,from_date,thru_date,successful_login,last_updated_stamp)
    SELECT 'ProofExternal',d,d+interval '1 second','Y',CASE WHEN i>1 THEN d+interval '2 seconds' END
    FROM generate_series(1,200016) AS g(i)
    CROSS JOIN LATERAL (SELECT timestamp '2020-01-01'+interval '1 minute'*i AS d) AS t;
    INSERT INTO entity_audit_log(audit_history_seq_id,changed_entity_name,changed_field_name,
        pk_primary_value,pk_secondary_value,pk_rest_combined_value,old_value_text,changed_date,last_updated_stamp)
    VALUES ('ProofChange','moqui.security.UserGroupMember','thruDate','ProofGroup','ProofExternal',
        'fromDate:''1577836800000''','1596240000000','2020-07-01','2020-07-01'),
        ('ProofDeleted','moqui.security.UserGroupMember','thruDate','ProofGroup','FormerUser',
        'fromDate:''1577836800000''','1596240000000','2020-08-01','2020-08-01');
    COMMIT;""")
    assert query("SELECT count(*) FROM user_login_history") == "200017"
    passwd = secrets.token_hex(24)
    query(f"""CREATE ROLE snapshot_reader LOGIN PASSWORD '{passwd}';
        GRANT CONNECT ON DATABASE moqui TO snapshot_reader;
        GRANT USAGE ON SCHEMA public TO snapshot_reader;
        GRANT SELECT ON user_group_member,user_group_permission,user_authc_factor,entity_audit_log TO snapshot_reader;
        GRANT SELECT (user_id,from_date,thru_date,successful_login,visit_id,last_updated_stamp) ON user_login_history TO snapshot_reader;
        ALTER DATABASE moqui SET default_transaction_read_only=on;""")
    dump = home / "source.dump"
    with dump.open("wb") as f:
        subprocess.run(["docker", "exec", cid, "pg_dump", "-Fc", "-U", "postgres", "moqui"], stdout=f, check=True)
    snapshot = hashlib.sha256(dump.read_bytes()).hexdigest()
    (home / "source.json").write_text(
        json.dumps(
            {
                "snapshot": snapshot,
                "db_type": "postgres",
                "time_zone": "UTC",
                "server_time_zone": "UTC",
                "host": "127.0.0.1",
                "port": int(config["port"]),
                "database": "moqui",
                "user": "snapshot_reader",
                "password": passwd,
                "crypt": {
                    "pass": config["crypt_pass"],
                    "salt": "20201202",
                    "iterations": 10,
                    "algorithm": "PBEWithHmacSHA256AndAES_128",
                },
            }
        )
    )
    print(snapshot, dump.stat().st_size)
elif sys.argv[1] == "inventory":
    model = json.loads(Path("target/data-model/model/original/java.json").read_text())["entities"]
    entity = {e["table"].lower(): e for e in model.values() if not e["isView"]}
    sql = """SELECT format('SELECT %L, count(*) FROM %I',tablename,tablename)
        FROM pg_tables WHERE schemaname='public' ORDER BY tablename"""
    counts = dict(line.split("|") for line in query(";\n".join(query(sql).splitlines()) + ";").splitlines())
    keys = dict(
        line.split("|")
        for line in query("""SELECT t.relname, string_agg(a.attname,',' ORDER BY k.n)
        FROM pg_constraint c JOIN pg_class t ON t.oid=c.conrelid
        CROSS JOIN LATERAL unnest(c.conkey) WITH ORDINALITY k(attnum,n)
        JOIN pg_attribute a ON a.attrelid=t.oid AND a.attnum=k.attnum
        WHERE c.contype='p' AND t.relnamespace='public'::regnamespace GROUP BY t.relname""").splitlines()
    )
    # Retired dated associations (K1, R2). Never treat a populated site table as an empty exclusion.
    retired = {
        "asset_standard_cost",
        "billing_account_party",
        "empl_class_responsibility",
        "empl_position_responsibility",
        "financial_account_party",
        "gl_account_party",
        "gl_budget_xref",
        "market_interest",
        "party_carrier_account",
        "product_category_party",
        "product_work_effort",
        "subscription_delivery",
        "tax_authority_assoc",
    }
    dispositions = {
        "user_group_member": (
            "convert",
            "userGroupMemberId",
            "ProofGroup / ProofExternal periods, referenced by entity_audit_log",
        ),
        "user_group_permission": (
            "convert",
            "userGroupPermissionId",
            "ProofGroup / PROOF_READ and the ADMIN_PASSWORD seed override",
        ),
        "user_login_history": (
            "convert",
            "userLoginHistoryId",
            "ProofExternal only, omit passwordUsed, no visits",
        ),
        "user_authc_factor": ("convert", "factorId", "ProofFactor only, rekey and reseal factorOption"),
        "entity_audit_log": (
            "convert",
            "auditHistorySeqId",
            "--set java-grants for the grants, then --set java-audit",
        ),
        "user_group": ("exclude", "-", "Reference data supplied by the target seed and the ProofGroup repair"),
    }
    # the tables the import sets convert, each with its set (docs/tools/Database.md, The Java import sets)
    mapped = {
        "java-events": ["user_password_history", "entity_sync_history", "system_message_error"],
        "java-aliases": ["screen_path_alias"],
        "java-party-facts": ["party_badge_scan", "party_dimension"],
        "java-party-points": ["party_geo_point"],
        "java-identifications": ["party_identification", "asset_identification", "product_identification", "product_other_identification"],
        "java-classifications": ["party_classification_appl"],
        "java-party-contacts": ["party_contact_mech"],
        "java-facility-links": ["facility_contact_mech", "facility_group_member", "facility_party"],
        "java-catalog-links": ["product_category_member", "product_category_rollup", "product_feature_group_appl", "product_category_feat_grp_appl"],
        "java-store-links": ["product_store_party", "product_store_facility", "product_store_group_member", "product_store_group_party", "product_party", "product_feature_appl", "product_subscription_resource"],
        "java-merchandising": ["product_assoc", "product_store_category", "product_store_product"],
        "java-store-policies": ["product_store_setting", "product_store_email"],
        "java-work-links": ["work_effort_assoc"],
        "java-work-assignments": ["work_effort_party", "work_effort_asset_assign", "work_effort_contact_mech", "work_effort_product"],
        "java-asset-links": ["asset_party_assignment", "asset_pool_party", "asset_pool_store", "asset_meter"],
        "java-people": ["employment_leave", "employment_pay_history", "employment_pay_detail", "empl_position_class_skill", "payroll_garnish_min_wage"],
        "java-business-roles": ["request_party", "requirement_party", "sales_opportunity_party", "gl_account_category_member", "tax_authority_party"],
        "java-marketing": ["marketing_campaign", "contact_list_party", "marketing_campaign_party", "market_segment_party", "contact_list_email", "tracking_code_visit"],
        "java-orders": ["order_header", "order_part", "order_item", "order_part_contact_mech", "order_part_party", "order_part_term", "order_item_party", "order_item_work_effort", "order_item_billing", "shipment_item_source", "order_content"],
        "java-owners": ["request", "requirement", "work_effort", "return_header", "return_item", "return_item_billing", "return_contact_mech", "return_system_message", "budget", "budget_item", "budget_item_detail", "budget_party", "budget_revision", "budget_revision_impact", "budget_scenario_application", "tax_statement", "physical_inventory", "physical_inventory_count", "asset_issuance", "asset_receipt", "asset_detail", "subscription", "product_review"],
        "java-approvals": ["order_decision", "order_decision_reason", "budget_review"],
        "java-invoices": ["invoice", "invoice_item", "invoice_party"],
        "java-payments": ["payment", "payment_application", "payment_method_trans", "acctg_trans", "acctg_trans_entry"],
        "java-sequences": ["sequence_value_item"],
        "java-prices": ["product_price", "product_price_modify", "product_price_modify_parameter"],
        "java-ledger-config": ["invoice_type_trans_type", "item_type_gl_account", "payment_instrument_gl_account", "payment_type_gl_account", "tax_authority_gl_account", "variance_reason_gl_account"],
        "java-files": ["db_resource", "db_resource_file", "db_resource_file_history"],
        "java-content": ["invoice_content", "payment_content", "payment_method_content", "agreement_content", "request_content", "facility_content", "communication_event_content", "asset_maintenance_content", "party_content"],
        "java-notes": ["party_note", "order_note", "request_note", "work_effort_note", "facility_note", "marketing_campaign_note"],
    }
    mapped = {table: name for name, tables in mapped.items() for table in tables}
    unknown = set(counts) - entity.keys()
    if unknown:
        raise ValueError(f"Unmapped physical tables: {unknown}")
    with (home / "inventory.tsv").open("w") as output:
        writer = csv.writer(output, delimiter="\t", lineterminator="\n")
        writer.writerow(
            [
                "table",
                "component",
                "source_rows",
                "source_key",
                "extensions",
                "disposition",
                "target",
                "target_key",
                "mapping_or_reason",
            ]
        )
        for name, count in counts.items():
            e = entity[name]
            how, key, reason = dispositions.get(name, ("exclude", "-", "outside java-proof-1"))
            if name not in dispositions and name in mapped:
                how, reason = "mapped", "--set " + mapped[name]
            if name in retired:
                how = "review" if int(count) else "exclude"
                reason = "K1 retired, review site data before cutover" if int(count) else "K1 retired, empty source"
            writer.writerow(
                [
                    name,
                    e["component"],
                    count,
                    keys.get(name, "-"),
                    len(e["extensions"]),
                    how,
                    e["fullName"] if how == "convert" else "-",
                    key,
                    reason,
                ]
            )
    print(
        len(counts),
        "tables",
        sum(map(int, counts.values())),
        "rows, missing physical tables:",
        sorted(entity.keys() - counts.keys()),
    )
