"""Run the isolated restart acceptance test with a frozen Java PostgreSQL fixture."""

import hashlib
import json
import os
import secrets
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path.cwd()
WORK = ROOT / "target/data-model"
JAVA = WORK / "java"
sys.path.insert(0, str(ROOT / "scripts/data-model"))
from postgres_single import execute, report

os.umask(0o077)
binary = Path(sys.argv[1]).resolve()
import binary as build  # noqa: E402

build.check(binary, ROOT)
snapshot = json.loads((JAVA / "source.json").read_text())["snapshot"]
assert hashlib.sha256((JAVA / "source.dump").read_bytes()).hexdigest() == snapshot
work = Path(tempfile.mkdtemp(prefix="restart-", dir=WORK))
print(work, flush=True)
journal = work / "map.db"
password = secrets.token_hex(20)
# A synthetic operator confined to the two disposable, non-serving targets.
operator = work / "operator.xml"
operator.write_text(f"""<entity-facade-xml type="install">
    <moqui.security.UserAccount userId="IMPORT_OPERATOR" username="operator" userFullName="Import operator"
        currentPassword="{hashlib.sha1(password.encode()).hexdigest()}" passwordHashType="SHA" locale="en_US" timeZone="UTC"/>
    <moqui.security.UserGroupMember userGroupMemberId="ProofOperator" userGroupId="ADMIN" userId="IMPORT_OPERATOR" fromDate="1265184000000"/>
    <moqui.security.UserGroup userGroupId="ImportMapping" description="Offline mapping operator"/>
    <moqui.security.UserGroupMember userGroupMemberId="ProofOperatorScope" userGroupId="ImportMapping" userId="IMPORT_OPERATOR" fromDate="1265184000000"/>
    <moqui.security.ArtifactGroup artifactGroupId="ProofTypes" description="Proof mappings"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="ProofTypes" artifactTypeEnumId="AT_ENTITY" nameIsPattern="N" inheritAuthz="N" artifactName="moqui.security.UserGroupMember"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="ProofTypes" artifactTypeEnumId="AT_ENTITY" nameIsPattern="N" inheritAuthz="N" artifactName="moqui.security.UserGroupPermission"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="ProofTypes" artifactTypeEnumId="AT_ENTITY" nameIsPattern="N" inheritAuthz="N" artifactName="moqui.security.UserLoginHistory"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="ProofTypes" artifactTypeEnumId="AT_ENTITY" nameIsPattern="N" inheritAuthz="N" artifactName="moqui.security.UserAuthcFactor"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="ProofTypes" artifactTypeEnumId="AT_ENTITY" nameIsPattern="N" inheritAuthz="N" artifactName="moqui.entity.EntityAuditLog"/>
    <moqui.security.ArtifactAuthz artifactAuthzId="SnapshotCreate" userGroupId="ImportMapping" artifactGroupId="ProofTypes" authzTypeEnumId="AUTHZT_ALLOW" authzActionEnumId="AUTHZA_CREATE"/>
    <moqui.security.ArtifactAuthz artifactAuthzId="SnapshotView" userGroupId="ImportMapping" artifactGroupId="ProofTypes" authzTypeEnumId="AUTHZT_ALLOW" authzActionEnumId="AUTHZA_VIEW"/>
    <moqui.security.ArtifactGroup artifactGroupId="ProofMeta" description="Check sequence reservations"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="ProofMeta" artifactTypeEnumId="AT_ENTITY" nameIsPattern="N" inheritAuthz="N" artifactName="moqui.entity.SequenceValueItem"/>
    <moqui.security.ArtifactAuthz artifactAuthzId="SnapshotMeta" userGroupId="ImportMapping" artifactGroupId="ProofMeta" authzTypeEnumId="AUTHZT_ALLOW" authzActionEnumId="AUTHZA_VIEW"/>
    <moqui.entity.SequenceValueItem seqName="moqui.security.UserGroupMember" seqNum="900010"/>
    <moqui.entity.SequenceValueItem seqName="moqui.security.UserGroupPermission" seqNum="900010"/>
    <moqui.entity.SequenceValueItem seqName="moqui.security.UserLoginHistory" seqNum="2000000"/>
</entity-facade-xml>""")
repair = work / "group.xml"
repair.write_text("""<entity-facade-xml type="install">
    <moqui.security.UserGroup userGroupId="ProofGroup" description="Isolated snapshot group"/>
</entity-facade-xml>""")
args = [
    "import-snapshot",
    "--set",
    "java-proof",
    "--source",
    JAVA / "source.json",
    "--snapshot",
    snapshot,
    "--journal",
    journal,
    "--operator",
    "operator",
    "--page-size",
    "2048",
]
times = {}


def run(runtime, name, *command, expect=None):
    log = runtime / (name + ".log")
    env = {k: v for k, v in os.environ.items() if not k.lower().startswith("moqui_")}
    env.update(
        MOQUI_RUNTIME=str(runtime),
        MOQUI_SHARED_RUNTIME="off",
        moqui_conf__user_facade__login__history_store="false",
    )
    start = time.monotonic()
    with log.open("wb") as f:
        p = subprocess.run(
            check=False,
            args=[binary, *command],
            env=env,
            input=password.encode() if command[0] == "import-snapshot" else b"",
            stdout=f,
            stderr=subprocess.STDOUT,
        )
    times[runtime.name + "/" + name] = round(time.monotonic() - start, 3)
    print(runtime.name, name, p.returncode, times[runtime.name + "/" + name], flush=True)
    data = log.read_text()
    if expect:
        assert p.returncode and expect in data, log
    else:
        assert p.returncode == 0 and " ERROR " not in data, log
        if command[0] == "import-snapshot":
            assert data.count("verified moqui.security.") == 3, log
    return data


def target(name):
    runtime = work / name
    comps = runtime / "components"
    comps.mkdir(parents=True)
    for group in ["base", "dev"]:
        (comps / group).symlink_to(ROOT / "runtime/components" / group)
    shutil.copy(ROOT / "runtime/components/components.xml", comps)
    shutil.copytree(ROOT / "runtime/conf", runtime / "conf")
    run(runtime, "seed", "load")
    run(runtime, "operator", "load", "location=" + str(operator))
    return runtime


def outcomes():
    with sqlite3.connect(journal) as db:
        return db.execute(
            "SELECT target,mapping,state,count(*) FROM outcome GROUP BY 1,2,3 ORDER BY 1,2,3"
        ).fetchall()


# Digest common data and each stamp in source-key order. The text is never fed to a mapper.
# Java stores UTC wall times and the target stores instants. Project both in UTC before JSON adds
# a zone suffix only to the target. Keep all fractional seconds in the comparison.
projections = []
for table, fields, order, which in [
    (
        "user_group_member",
        "user_group_id,user_id,from_date::timestamp,thru_date::timestamp",
        "from_date::timestamp",
        "user_id='ProofExternal'",
    ),
    (
        "user_group_permission",
        "user_group_id,user_permission_id,from_date::timestamp,thru_date::timestamp",
        "from_date::timestamp",
        "user_group_id='ProofGroup'",
    ),
    (
        "entity_audit_log",
        "audit_history_seq_id,changed_entity_name,changed_field_name,changed_date::timestamp,old_value_text",
        "audit_history_seq_id",
        "audit_history_seq_id IN ('ProofChange','ProofDeleted')",
    ),
    (
        "user_authc_factor",
        "user_id,from_date::timestamp,thru_date::timestamp,factor_type_enum_id",
        "user_id",
        "user_id='ProofExternal'",
    ),
    (
        "user_login_history",
        "user_id,from_date::timestamp,thru_date::timestamp,successful_login,visit_id",
        "user_id,from_date::timestamp",
        "user_id='ProofExternal'",
    ),
]:
    projections.append(f"""SELECT to_json(md5(string_agg(json_build_array({fields},last_updated_stamp::timestamp)::text,
                        '' ORDER BY {order}))) FROM {table} WHERE {which}""")
output = subprocess.check_output(
    ["python3", ROOT / "scripts/data-model/java.py", "query"],
    input="SET TIME ZONE 'UTC';" + ";".join(projections) + ";",
    text=True,
)
original = [json.loads(line) for line in output.splitlines()]
assert len(original) == len(projections) and all(original)


def verify(runtime):
    sql = [
        """SELECT json_build_array(count(*),count(distinct user_login_history_id),count(distinct from_date),
          count(*) FILTER (WHERE user_login_history_id::int BETWEEN 1000000 AND 1999999 AND visit_id IS NULL
            AND from_date=timestamp '2020-01-01'+interval '1 minute'*(user_login_history_id::int-1000000)
            AND ((user_login_history_id='1000000' AND successful_login='N' AND thru_date IS NULL)
            OR (successful_login='Y' AND thru_date=from_date+interval '1 second'
                AND last_updated_stamp IS NOT DISTINCT FROM
                CASE WHEN user_login_history_id<>'1000001' THEN from_date+interval '2 seconds' END))),
          md5(string_agg(to_jsonb(t)::text,'' ORDER BY user_login_history_id)))
          FROM user_login_history t WHERE user_id='ProofExternal'""",
        """SELECT jsonb_agg(to_jsonb(t) ORDER BY user_group_member_id) FROM user_group_member t WHERE user_group_id='ProofGroup'""",
        """SELECT jsonb_agg(to_jsonb(t) ORDER BY user_group_permission_id) FROM user_group_permission t WHERE user_group_id='ProofGroup'""",
        """SELECT jsonb_agg(to_jsonb(t) ORDER BY audit_history_seq_id) FROM entity_audit_log t WHERE audit_history_seq_id IN ('ProofChange','ProofDeleted')""",
        """SELECT to_jsonb(t)-'factor_option' FROM user_authc_factor t WHERE factor_id='MigratedFactor' AND
            factor_option IS NOT NULL AND factor_option NOT LIKE '%snapshot@example.invalid%'""",
        """SELECT to_json(count(*)) FROM user_group_permission WHERE user_group_id='ADMIN' AND user_permission_id='ADMIN_PASSWORD'
            AND from_date=timestamp '1970-01-01' AND user_group_permission_id='SEED_UGP_0020' AND thru_date IS NULL""",
        """SELECT to_json(count(*)) FROM information_schema.columns WHERE table_name='user_login_history' AND column_name='password_used'""",
        """SELECT to_json(count(*)) FROM pg_constraint WHERE NOT convalidated AND connamespace='public'::regnamespace""",
        """SELECT jsonb_object_agg(t.relname,a.attname) FROM pg_constraint c JOIN pg_class t ON c.conrelid=t.oid
            JOIN pg_attribute a ON a.attrelid=t.oid AND a.attnum=c.conkey[1]
            WHERE c.contype='p' AND cardinality(c.conkey)=1 AND t.relname IN
            ('user_group_member','user_group_permission','user_login_history')""",
        """SELECT to_json(count(*)) FROM user_group_member WHERE user_group_member_id='RetiredProofMember'""",
        """SELECT to_json(count(DISTINCT conrelid)) FROM pg_constraint
            WHERE contype='f' AND convalidated AND confrelid='user_group'::regclass
            AND conrelid IN ('user_group_member'::regclass,'user_group_permission'::regclass)""",
        *projections,
    ]
    result = execute(runtime, [report(q) for q in sql])
    history, members, permissions, audit, factor, override, passwords, invalid, keys, retired, fks, *copied = (
        result
    )
    assert fks == 2 and copied == original, (fks, copied, original)
    assert history[:4] == [200017] * 4, history
    assert [r["user_group_member_id"] for r in members] == ["900001", "900002"]
    assert all(r["user_id"] == "ProofExternal" for r in members)
    assert members[0]["thru_date"][:10] == "2021-01-01" and members[1]["from_date"][:10] == "2100-01-01"
    assert len(permissions) == 1 and permissions[0]["user_permission_id"] == "PROOF_READ"
    assert [r["pk_primary_value"] for r in audit] == [members[0]["user_group_member_id"], "RetiredProofMember"]
    for row, user in zip(audit, ["ProofExternal", "FormerUser"]):
        assert json.loads(row["business_identity_json"])["fields"]["userId"] == user
        assert json.loads(row["original_key_json"])["rest"] == "fromDate:'1577836800000'"
        assert row["pk_secondary_value"] == user and row["pk_rest_combined_value"] == "ProofGroup"
    assert factor["user_id"] == "ProofExternal"
    assert (override, passwords, invalid, retired) == (1, 0, 0, 0)
    assert keys == {
        table: table + "_id" for table in ["user_group_member", "user_group_permission", "user_login_history"]
    }
    return result


a = target("resumed")
# The first history page commits. Its journal cursor does not. The missing group rejects the grants.
run(
    a,
    "interrupt",
    *args,
    "--create",
    "--interrupt-after-page",
    "5",
    expect="Requested interruption after writing user_login_history",
)
pending = {(m, s): n for _, m, s, n in outcomes()}
assert pending["user_login_history", "pending"] == 2048, pending
assert execute(a, [report("SELECT to_json(count(*)) FROM user_login_history WHERE user_id='ProofExternal'")]) == [
    2048
]
run(a, "continue", *args, expect="Incomplete snapshot import")
blocked = {(m, s): n for _, m, s, n in outcomes()}
assert (
    blocked["user_group_member", "excluded"] == 2
    and blocked["user_group_member", "failed"] == 2
    and blocked["user_group_permission", "failed"] == 1
), blocked
assert blocked["entity_audit_log", "blocked"] == 1 and blocked["entity_audit_log", "written"] == 1
assert blocked["user_login_history", "written"] == 200017 and blocked["user_authc_factor", "written"] == 1
run(a, "repair", "load", "location=" + str(repair))
run(a, "retry", *args)
b = target("uninterrupted")
run(b, "group", "load", "location=" + str(repair))
run(b, "complete", *args)
first = verify(a)
assert verify(b) == first
for runtime in [a, b]:
    for n in [1, 2]:
        run(runtime, "reseed" + str(n), "load")
        assert verify(runtime) == first
    run(runtime, "verify", *args)
results = outcomes()
for target_id in {r[0] for r in results}:
    table_counts = {(m, status): n for t, m, status, n in results if t == target_id}
    assert table_counts == {
        ("user_group_member", "written"): 2,
        ("user_group_member", "excluded"): 2,
        ("user_group_permission", "written"): 2,
        ("user_group_permission", "excluded"): 26,
        ("user_login_history", "written"): 200017,
        ("user_authc_factor", "written"): 1,
        ("user_authc_factor", "excluded"): 1,
        ("entity_audit_log", "written"): 2,
        ("entity_audit_log", "excluded"): 12,
    }, table_counts
with sqlite3.connect(journal) as db:
    assert db.execute("SELECT count(*) FROM etl_key_map").fetchone()[0] == 200024
    assert db.execute("SELECT count(*) FROM etl_set_run").fetchone()[0] == 2
    assert db.execute("SELECT count(*) FROM outcome WHERE state NOT IN ('written','excluded')").fetchone()[0] == 0
    assert db.execute("SELECT count(*) FROM outcome WHERE state='written'").fetchone()[0] == 400048
    assert db.execute("SELECT count(*) FROM outcome WHERE state='excluded'").fetchone()[0] == 82
data = {
    "snapshot": snapshot,
    "seconds": times,
    "journal_bytes": journal.stat().st_size,
    "history_digest": first[0][-1],
    "outcomes": [r[1:] for r in results[: len(results) // 2]],
}
(work / "result.json").write_text(json.dumps(data, indent=2) + "\n")
print(data)
