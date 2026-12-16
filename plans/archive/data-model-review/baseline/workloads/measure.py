"""Measure the PostgreSQL portion of five model reads on a disposable release runtime."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
# The checkout measured is the current directory, as for the other baseline scripts: run these scripts from a worktree
# of the pinned revision to repeat the recorded run (../README.md).
ROOT = Path.cwd()
RUNS = ROOT / "target/data-model/workloads"
SAMPLES = 20
ROWS = 10000

# One row for every n from 1 through ROWS in each relation. Existing keys, indexes
# and constraints stay active. Keep the UTC observation instant at 2025-01-01.
INSERTS = {
    "user_group_member": """(user_group_id, user_id, from_date, thru_date)
        SELECT CASE WHEN n%5=0 THEN 'WG' ELSE 'WG'||(n%997) END, 'WU'||(n%5),
               date '2025-01-01' + (n/5-1999), date '2025-01-01' + (n/5-1998)""",
    "product_price": """(product_price_id, product_id, price_type_enum_id, price_uom_id, price, from_date, thru_date)
        SELECT 'WP'||n, 'WI'||(n%100), 'PptCurrent', 'USD', n,
               date '2025-01-01' + (n/100-99), date '2025-01-01' + (n/100-98)""",
    "invoice": """(invoice_id, from_party_id, to_party_id, status_id, invoice_date, invoice_total)
        SELECT 'WB'||n, 'WO'||(n%20), 'WC'||(n%7), 'InvoiceSent',
               timestamp '2024-01-01' + n * interval '1 minute', n""",
    "approval": """(approval_id, approval_kind_enum_id, organization_party_id, status_id, requested_date)
        SELECT 'WA'||n, 'PakLeave', 'WO'||(n%20), CASE WHEN n%100=0 THEN 'ApvPending' ELSE 'ApvApproved' END,
               timestamp '2024-01-01' + n * interval '1 minute'""",
    "notification_message": """(notification_message_id, topic, sent_date, message_json)
        SELECT 'WN'||n, 'PeopleLeaveApproval', timestamp '2024-01-01' + n * interval '1 minute',
               json_build_object('approvalId','WA'||n)::text""",
    "notification_message_user": """(notification_message_id, user_id) SELECT 'WN'||n, 'WU'||(n%25)""",
    "message_delivery": """(delivery_id, event_key, state_enum_id, next_attempt_date)
        SELECT 'WD'||n, 'WE'||n,
               CASE n%10 WHEN 0 THEN 'MdsQueued' WHEN 1 THEN 'MdsRetry'
                         WHEN 2 THEN 'MdsUncertain' ELSE 'MdsSent' END,
               timestamp '2025-01-01' + (n-5000) * interval '1 minute'""",
}

# Each pair gives a measured SELECT and the projection used only to check its results. The inbox reads the user's notices and,
# as mantle/approval/Approvals.js inbox does, the waiting approvals of the organizations the user is on the staff of
# (APPR_ORG_STATUS). Check both before reporting.
NOTICES = list(range(10000, 5000, -25))
PEOPLE_KINDS = ",".join(f"'{kind}'" for kind in (
    "PakPosition", "PakEmploymentChange", "PakLeave", "PakAttendance", "PakExpenseClaim", "PakAdvance", "PakOffer",
    "PakTraining", "PakReview", "PakPayrollConfig", "PakPayrollStructure", "PakPayChange", "PakPayAdjustment",
    "PakPayrollRun"))
READS = {
    "authorization": [("SELECT * FROM user_group_member WHERE user_id='WU0'",
                       "user_group_id, user_id, from_date, thru_date")],
    "quote_pricing": [("""SELECT * FROM product_price
        WHERE product_id='WI0' AND price_type_enum_id='PptCurrent' AND price_uom_id='USD'""",
                       "product_price_id, price, from_date, thru_date")],
    "organization_list": [("""SELECT * FROM invoice
        WHERE from_party_id='WO0' AND to_party_id IN ('WC0','WC1')
        AND status_id IN ('InvoiceFinalized','InvoiceSent','InvoiceAcked','InvoicePmtRecvd')
        ORDER BY invoice_date DESC, invoice_id LIMIT 50""", "invoice_id, invoice_total")],
    "approval_inbox": [("""SELECT notification_message_id, message_json, notification_message.sent_date
        FROM notification_message JOIN notification_message_user USING (notification_message_id)
        WHERE user_id='WU0' AND topic IN ('PeoplePositionApproval','PeopleEmploymentChangeApproval',
            'PeopleLeaveApproval','PeopleAttendanceApproval','PeopleExpenseApproval','PeopleAdvanceApproval',
            'PeopleOfferApproval','PeopleTrainingApproval','PeopleReviewStep','PeoplePayrollConfigApproval',
            'PeoplePayAdjustmentApproval','PayrollRunApproval')
        ORDER BY notification_message.sent_date DESC LIMIT 200""", "message_json::jsonb->>'approvalId' AS id"),
        (f"""SELECT * FROM approval WHERE organization_party_id IN ('WO0') AND status_id='ApvPending'
            AND approval_kind_enum_id IN ({PEOPLE_KINDS}) ORDER BY requested_date DESC, approval_id LIMIT 500""",
         "approval_id")],
    "delivery_recovery": [("""SELECT * FROM message_delivery
        WHERE state_enum_id IN ('MdsQueued','MdsRetry') AND next_attempt_date <= timestamp '2025-01-01'
        ORDER BY next_attempt_date LIMIT 50""", "delivery_id, state_enum_id")],
}


def fresh_runtime(binary):
    RUNS.mkdir(parents=True, exist_ok=True)
    runtime = Path(tempfile.mkdtemp(prefix="pg-", dir=RUNS))
    print(f"Runtime and local output in {runtime}", flush=True)
    (runtime / "components").symlink_to(ROOT / "runtime/components")
    shutil.copytree(ROOT / "runtime/conf", runtime / "conf")
    env = {k: v for k, v in os.environ.items() if not k.lower().startswith("moqui_")}
    env.update(MOQUI_RUNTIME=str(runtime), MOQUI_SHARED_RUNTIME="off")
    log = runtime / "load.log"
    with log.open("w") as output:
        status = subprocess.run([binary, "load"], stdout=output, stderr=subprocess.STDOUT, env=env)
    content = log.read_text()
    if status.returncode or " ERROR " in content or "host  Loaded [" not in content:
        raise RuntimeError(f"Check {log} for failed files or startup errors")
    return runtime


def execute(runtime, statements, database="moqui"):
    # Each standalone process starts with empty PostgreSQL buffers and no listening socket.
    postgres, = runtime.glob("install/postgres/*/bin/postgres")
    commands = ["SET timezone='UTC'", *statements]
    process = subprocess.run(
        [postgres, "--single", "-j", "-D", runtime / "db/embedded/data", database],
        input="".join(sql.strip() + ";\n\n" for sql in commands), text=True, capture_output=True,
    )
    failure = re.search(r"ERROR:|FATAL:|PANIC:", process.stderr)
    if process.returncode or failure:
        start = failure.start() if failure else 0
        raise RuntimeError(process.stderr[start:start+3000])
    return [json.loads(line.split("DATA ", 1)[1]) for line in process.stderr.splitlines() if "LOG:  DATA " in line]


def explain(sql):
    return f"""DO $body$ DECLARE result json; BEGIN
        EXECUTE $sql$EXPLAIN (ANALYZE, TIMING OFF, BUFFERS, WAL, FORMAT JSON) {sql}$sql$ INTO result;
        RAISE LOG 'DATA %', result::jsonb->0;
    END $body$"""


def report(sql):
    return f"DO $body$ BEGIN RAISE LOG 'DATA %', ({sql}); END $body$"


def fixture(runtime):
    preparation = [
        "INSERT INTO user_group(user_group_id) VALUES ('WG')",
        "INSERT INTO user_group(user_group_id) SELECT 'WG'||n FROM generate_series(0,996) AS n",
        "INSERT INTO product(product_id) SELECT 'WI'||n FROM generate_series(0,99) AS n",
        "INSERT INTO party(party_id) SELECT 'WO'||n FROM generate_series(0,19) AS n",
        "INSERT INTO party(party_id) SELECT 'WC'||n FROM generate_series(0,6) AS n",
    ]
    writes = [explain(f"INSERT INTO {table} {fields} FROM generate_series(1,{ROWS}) AS n")
              for table, fields in INSERTS.items()]
    sizes = [report(f"SELECT json_build_array(count(*), pg_indexes_size('{table}')) FROM {table}")
             for table in INSERTS]
    records = execute(runtime, preparation + sizes + writes + [f"ANALYZE {table}" for table in INSERTS] + sizes)
    result = {}
    width = len(INSERTS)
    if len(records) != 3 * width:
        raise ValueError("Incomplete fixture metrics")
    for i, table in enumerate(INSERTS):
        before, plan, after = records[i], records[i + width], records[i + 2 * width]
        if after[0] - before[0] != ROWS:
            raise ValueError(f"Wrong fixture size for {table}")
        result[table] = dict(rows_total=after[0], index_bytes=after[1], index_growth_bytes=after[1] - before[1],
                             insert_ms=plan["Execution Time"], wal_bytes=plan["Plan"]["WAL Bytes"])
    return result


def check(runtime):
    checks = []
    for workload in READS.values():
        for query, fields in workload:
            checks.append(report(f"SELECT jsonb_agg(t ORDER BY t::text) FROM (SELECT {fields} FROM ({query}) q) t"))
    records = execute(runtime, checks)
    membership, price, invoices, notices, approvals, deliveries = records

    def active(row):
        return row["from_date"][:10] <= "2025-01-01" < row["thru_date"][:10]

    expected_bills = [f"WB{n}" for n in range(10000, 0, -20) if n%7 < 2][:50]
    expected_due = [f"WD{n}" for n in range(1, 5001) if n%10 < 2][:50]
    if not (len(membership) == 2000 and [r["user_group_id"] for r in membership if active(r)] == ["WG"]
            and len(price) == 100 and [r["price"] for r in price if active(r)] == [9900]
            and sorted(r["invoice_id"] for r in invoices) == sorted(expected_bills)
            and sorted(r["id"] for r in notices) == sorted(f"WA{n}" for n in NOTICES)
            and sorted(r["approval_id"] for r in approvals) == sorted(f"WA{n}" for n in range(1, ROWS + 1) if n%100 == 0)
            and sorted(r["delivery_id"] for r in deliveries) == sorted(expected_due)):
        raise ValueError("Unexpected workload results")
    return records


def access_paths(node):
    label = node["Node Type"]
    for field in ("Relation Name", "Index Name"):
        if field in node:
            label += " " + node[field]
    return [label] + [path for child in node.get("Plans", []) for path in access_paths(child)]


def sample(runtime, queries, expected):
    calls = [explain(sql) for sql, fields in queries]
    cold, warm = [], []
    for _ in range(SAMPLES):
        results = execute(runtime, calls * 3)
        if [x["Plan"]["Actual Rows"] for x in results] != [len(rows) for rows in expected] * 3:
            raise ValueError("Measured row counts changed")
        for i in range(0, len(results), len(calls)):
            batch = results[i:i + len(calls)]
            (warm if i else cold).append(sum(p["Planning Time"] + p["Execution Time"] for p in batch))

    def summary(values):
        return dict(samples=len(values), median_ms=round(statistics.median(values), 4),
                    p95_ms=round(sorted(values)[math.ceil(0.95 * len(values)) - 1], 4))

    digest = hashlib.sha256(json.dumps(expected, sort_keys=True).encode()).hexdigest()
    return dict(calls=len(calls), rows=[len(rows) for rows in expected], result_sha256=digest,
                cold=summary(cold), warm=summary(warm), plans=[access_paths(r["Plan"]) for r in batch]), batch


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/moqui")
    args = parser.parse_args()
    runtime = fresh_runtime(args.binary.resolve())
    inserts = fixture(runtime)
    records = check(runtime)
    metrics, plans = {}, {}
    baseline = json.loads((HERE / "measurements.json").read_text())
    for table, original in baseline["writes"].items():
        if inserts[table]["rows_total"] != original["rows_total"]:
            raise ValueError(f"Data volume changed for {table}")
    for name, queries in READS.items():
        metrics[name], plans[name] = sample(runtime, queries, records[:len(queries)])
        if metrics[name]["result_sha256"] != baseline["reads"][name]["result_sha256"]:
            raise ValueError(f"Result changed for {name}")
        records = records[len(queries):]
    (runtime / "plans.json").write_text(json.dumps(plans, indent=2) + "\n")
    version, = execute(runtime, [report("SELECT to_json(current_setting('server_version'))")])
    data = dict(postgres=version, inserted_per_table=ROWS, writes=inserts, reads=metrics)
    result = runtime / "measurements.json"
    result.write_text(json.dumps(data, indent=2) + "\n")
    print(result)


if __name__ == "__main__":
    main()
