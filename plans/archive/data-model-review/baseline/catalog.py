"""Capture physical schemas from fresh local containers. Run at the MR root."""
import argparse
import hashlib
import os
from pathlib import Path
import re
import secrets
import sys
import shutil
from subprocess import CalledProcessError, check_output, run
import tempfile
import time

ROOT = Path.cwd()
COMPONENTS = ROOT / "runtime/components"
# Pinned by digest, the images of the recorded capture (postgres:18, mysql:8, mariadb:11.4 then): a floating tag moves to
# another minor release, whose catalog output differs from the recorded hashes.
IMAGES = {
    "postgres": "postgres@sha256:edb0c08dc33befd0262ab3b5cf1c4f3f8cfd8b09e88c05b45adee29d6761ddb6",
    "mysql8": "mysql@sha256:76f0358884cb92d9a086d24e5671c38048d3fef40f2588703d73eb55392d6b69",
    "mysql": "mariadb@sha256:250e1609e93c0e6aecf64bfbab2d84d5e89d2481540fe77447ff6c855c3b1873",
}
SETS = {"framework": ("base", "dev"), "apps": ("base", "addon", "dev", "test")}
PG = """
select 'column', n.nspname::text, c.relname::text, a.attnum::text, a.attname::text,
       format_type(a.atttypid,a.atttypmod), a.attnotnull::text,
       coalesce(pg_get_expr(d.adbin,d.adrelid),'')
from pg_attribute a join pg_class c on c.oid=a.attrelid
join pg_namespace n on n.oid=c.relnamespace
left join pg_attrdef d on d.adrelid=c.oid and d.adnum=a.attnum
where a.attnum>0 and not a.attisdropped and c.relkind in ('r','p')
and n.nspname not in ('pg_catalog','information_schema')
union all
select 'constraint', n.nspname::text, c.relname::text, k.conname::text, pg_get_constraintdef(k.oid), '', '', ''
from pg_constraint k join pg_class c on c.oid=k.conrelid
join pg_namespace n on n.oid=c.relnamespace
where n.nspname not in ('pg_catalog','information_schema')
union all
select 'index', schemaname::text, tablename::text, indexname::text, indexdef, '', '', ''
from pg_indexes where schemaname not in ('pg_catalog','information_schema')
"""
MYSQL = """
select 'column', table_name, ordinal_position, column_name, column_type, is_nullable,
       column_default, collation_name, extra
from information_schema.columns where table_schema=database();
select 'constraint', k.table_name, k.constraint_name, k.ordinal_position, k.column_name,
       k.referenced_table_name, k.referenced_column_name, r.update_rule, r.delete_rule
from information_schema.key_column_usage k left join information_schema.referential_constraints r
 on r.constraint_schema=k.constraint_schema and r.constraint_name=k.constraint_name
 and r.table_name=k.table_name where k.table_schema=database();
select 'index', table_name, index_name, seq_in_index, column_name, non_unique, index_type,
       sub_part, collation from information_schema.statistics where table_schema=database()
"""


def command(*args, **kwargs):
    return check_output(args, text=True, **kwargs).rstrip("\n")


def snapshot(out, binary, dialect, kind):
    pg = dialect == "postgres"
    image = IMAGES[dialect]
    port = "5432" if pg else "3306"
    password = secrets.token_hex(20)
    env = dict(os.environ, POSTGRES_PASSWORD=password, MYSQL_ROOT_PASSWORD=password)
    start = ["docker", "run", "--rm", "-d", "-p", "127.0.0.1::" + port, "-e",
             "POSTGRES_PASSWORD" if pg else "MYSQL_ROOT_PASSWORD"]
    cid = command(*start, image, env=env)
    try:
        image_id = command("docker", "inspect", "-f", "{{.Image}}", cid)
        print(kind, dialect, command("docker", "image", "inspect", "-f", "{{index .RepoDigests 0}}", image_id),
              file=sys.stderr)
        docker = ["docker", "exec", cid]
        if pg:
            sql = [*docker, "psql", "-XAt", "-F", "\t", "-U", "postgres", "-v", "ON_ERROR_STOP=1"]
        else:
            sql = ["docker", "exec", "-e", "MYSQL_PWD", cid,
                   "mysql" if dialect == "mysql8" else "mariadb", "-BN", "-h127.0.0.1"]
            env["MYSQL_PWD"] = password
        for _ in range(150):
            if run([*sql, "-e" if not pg else "-c", "select 1"], env=env,
                   capture_output=True).returncode == 0 and (not pg or
                   command(*docker, "cat", "/proc/1/comm") == "postgres"):
                break
            time.sleep(1)
        else:
            raise RuntimeError("Database startup timed out")
        for db in ("moqui", "moqui_content"):
            command(*sql, "-c" if pg else "-e", "create database " + db, env=env)
        runtime = out / (dialect + "-" + kind)
        (runtime / "components").mkdir(parents=True)
        shutil.copytree(ROOT / "runtime/conf", runtime / "conf")
        shutil.copy(COMPONENTS / "components.xml", runtime / "components")
        for name in SETS[kind]:
            (runtime / "components" / name).symlink_to(COMPONENTS / name)
        settings = dict(host="127.0.0.1", port=command("docker", "port", cid, port).split(":")[-1],
                        user="postgres" if pg else "root", password=password, sslmode="disable",
                        database_conf_name=dialect)
        child = {k: v for k, v in os.environ.items() if not k.lower().startswith("moqui_")}
        child.update(MOQUI_RUNTIME=str(runtime), MOQUI_SHARED_RUNTIME="off")
        for group, db in [("TRANSACTIONAL", "moqui"), ("CONTENT", "moqui_content")]:
            for key, value in dict(settings, database=db).items():
                child[f"moqui_conf__entity_facade__datasource__{group}__{key}"] = value
        with (runtime / "load.log").open("w") as log:
            result = run([binary, "load", "types=seed,seed-initial,install"],
                         env=child, stdout=log, stderr=-2)
        log = (runtime / "load.log").read_text()
        # A load may leave useful evidence of missing tables even when it returns success.
        failed = (result.returncode or " ERROR " in log or "host  Loaded [" not in log
                  or re.search(r"\b[1-9]\d* (?:errors?|failed files?)\b", log))
        if failed:
            print(f"Partial capture, inspect {runtime}/load.log", file=sys.stderr)
        for db in ("moqui", "moqui_content"):
            output = command(*sql, db, "-c" if pg else "-e", PG if pg else MYSQL, env=env)
            lines = sorted(output.splitlines())
            if not all(any(line.startswith(tag + "\t") for line in lines)
                       for tag in ["column", "constraint", "index"]):
                raise RuntimeError(f"Incomplete {db} catalog")
            if any(len(row.split("\t")) != (8 if pg else 9) for row in lines):
                raise RuntimeError(f"Malformed {db} catalog")
            data = ("\n".join(lines) + "\n").encode()
            path = out / f"{kind}-{dialect}-{db}.tsv"
            path.write_bytes(data)
            print(hashlib.sha256(data).hexdigest(), "", path.name, flush=True)
        return not failed
    finally:
        command("docker", "stop", cid)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", default="target/release/moqui", type=Path)
    parser.add_argument("--dialect", choices=IMAGES)
    parser.add_argument("--components", choices=SETS)
    args = parser.parse_args()
    base = ROOT / "target/data-model"
    base.mkdir(parents=True, exist_ok=True)
    out = Path(tempfile.mkdtemp(prefix="catalog-", dir=base))
    print(out, flush=True)
    ok = True
    for dialect in ([args.dialect] if args.dialect else IMAGES):
        for kind in ([args.components] if args.components else SETS):
            try:
                if not snapshot(out, args.binary.resolve(), dialect, kind):
                    ok = False
            except (OSError, CalledProcessError, RuntimeError) as exc:
                print(kind, dialect, exc, file=sys.stderr)
                ok = False
    sys.exit(0 if ok else 1)
