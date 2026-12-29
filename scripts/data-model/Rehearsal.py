"""The full import rehearsal (plans/archive/Data-Model-Review.md §9 step 9), from the framework root; `./moq import-rehearsal`.

Freezes the Java source (a pg_dump of the database the settings name, or the empty Java schema of JavaSchema.py) into a
private PostgreSQL copy, imports every set of the registry in its order into two clean MR targets, one with each set
interrupted after its first page and resumed (CleanImportRestart.py's exercise) and one straight, compares the two, and
writes report.md and result.json: elapsed time, peak database space, restart time, row counts per set and outcome, the
reconciliation of history, access and balances, the source's extension columns and every source table's disposition
(inventory.tsv's rule, dispositions.py). The second target is a copy of the first's seeded database under a new
database oid, so the two start alike, stamps and all, and the journals tell them apart. The settings are a private file
(mode 0600: JSON, or NAME=value lines) and the environment, never the command line; docs/tools/Database.md, The import
rehearsal, names them.
"""

import argparse
import csv
import hashlib
import json
import os
import re
import secrets
import shutil
import socket
import sqlite3
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path.cwd()
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import binary as build  # noqa: E402
from dispositions import classify  # noqa: E402
import xml.etree.ElementTree as ET  # noqa: E402


def snake(name):
    return re.sub(r"(?<!^)([A-Z])", r"_\1", name).lower()


def target_model(components):
    """What the comparison of the two targets reads of their entity definitions: the sealed columns of each table
    (`encrypt="true"`: the ciphertext is random on each target, so the digest takes whether each holds a value; the
    importer's tests check a value opens again) and the tables of runtime entities (`runtime="true"`, R19: cluster
    and session state each target keeps on its own, left out)."""
    roots = []
    for component in components:
        base = ROOT / "runtime/components" / component
        roots += [base] if (base / "component.xml").is_file() else [d for d in sorted(base.iterdir()) if d.is_dir()]
    tables, sealed, runtime = {}, {}, set()
    extensions = []
    for root in roots:
        for path in sorted((root / "entity").rglob("*.xml")) if (root / "entity").is_dir() else []:
            try:
                top = ET.parse(path).getroot()
            except ET.ParseError:
                continue
            for node in top:
                name = (node.get("package") or "") + "." + (node.get("entity-name") or "")
                if node.tag == "entity":
                    table = (node.get("table-name") or snake(node.get("entity-name") or "")).lower()
                    tables[name] = table
                    if node.get("runtime") == "true":
                        runtime.add(table)
                if node.tag in ("entity", "extend-entity"):
                    extensions.append((name, node))
    for name, node in extensions:
        table = tables.get(name)
        for field in node.findall("field") if table else []:
            if field.get("encrypt") == "true":
                column = (field.get("column-name") or snake(field.get("name") or "")).lower()
                sealed.setdefault(table, []).append(column)
    return sealed, sorted(runtime)

# Columns a target fills on its own, left out of the comparison of the two targets, by table: the content store's key
# of a blob, random on each target, and when it stored it (the blob's id is its digest, which is compared, and its
# chunks' bytes are).
# A payment's version stamp, too: Payment is optimistic-locked, and java-copy-late's fill of its reference to a
# financial account transaction (create-only, so written after the payment) advances the stamp to the time of the fill,
# as every update of a versioned row does; its other columns are compared.
OWN_COLUMNS = {"content_blob": ["storage_key", "created_date", "last_updated_stamp"],
               "content_blob_chunk": ["storage_key", "last_updated_stamp"],
               "payment": ["last_updated_stamp"]}
# Rows each target writes on its own: the operator's account, which each sign-in updates.
OWN_ROWS = {"user_account": "user_id <> 'IMPORT_OPERATOR'"}
# The stamps a load gives a row, left out only where a seed load is compared with itself (the seed reload).
STAMPS = ["last_updated_stamp", "created_stamp", "created_tx_stamp", "last_updated_tx_stamp", "created_date"]
# The sets the registry holds that are not a source's: the command's own fixture and the synthetic proof.
NOT_A_SOURCE = {"fixture", "java-proof"}
# The source settings and the environment names that stand for them when the file leaves one out.
SETTINGS = {
    "host": "PGHOST",
    "port": "PGPORT",
    "database": "PGDATABASE",
    "user": "PGUSER",
    "password": "PGPASSWORD",
    "ssl_mode": "PGSSLMODE",
    "ssl_root_cert": "PGSSLROOTCERT",
    "time_zone": "JAVA_TIME_ZONE",
    "server_time_zone": "JAVA_SERVER_TIME_ZONE",
    "owner_as_of": "JAVA_OWNER_AS_OF",
    "content_index": "JAVA_CONTENT_INDEX",
    "password_hash_type": "JAVA_PASSWORD_HASH_TYPE",
}
CRYPT = {"pass": "JAVA_CRYPT_PASS", "salt": "JAVA_CRYPT_SALT", "iterations": "JAVA_CRYPT_ITERATIONS",
         "algorithm": "JAVA_CRYPT_ALGORITHM"}
# Java's own defaults for the three that go with the pass (MoquiDefaultConf.xml, entity_ds_crypt_*).
CRYPT_DEFAULTS = {"salt": "20201202", "iterations": "10", "algorithm": "PBEWithHmacSHA256AndAES_128"}
# The libpq settings pg_dump keeps from the environment besides those the settings give.
LIBPQ_KEPT = ("PGSSL", "PGSERVICE", "PGCONNECT_TIMEOUT", "PGGSS", "PGKRB", "PGREQUIRE", "PGTARGET")
LOOPBACK = {"127.0.0.1", "::1", "localhost"}


def parse_args():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--binary", type=Path, required=True, help="the moqui binary to import with")
    parser.add_argument("--settings", type=Path, help="the private source settings file (mode 0600)")
    parser.add_argument("--empty-schema", type=Path, metavar="JAVA_CHECKOUT",
                        help="make the empty Java schema of this checkout (JavaSchema.py) and rehearse on it")
    parser.add_argument("--dump", type=Path,
                        help="a frozen source already dumped (pg_dump -Fc), in place of dumping the settings' database: "
                             "the same snapshot again, to reuse its key maps")
    parser.add_argument("--fixture", type=Path, action="append", default=[], metavar="FILE",
                        help="SQL run into the source copy after its restore (rows of a test); part of the snapshot")
    parser.add_argument("--components", default="",
                        help="the targets' component sets and components, comma separated (default: base, dev and "
                             "every component of addon)")
    parser.add_argument("--sets", default="", help="only these sets, comma separated, in the registry's order")
    parser.add_argument("--dir", type=Path, help="the work directory (default target/import-rehearsal/<time>)")
    parser.add_argument("--maps", type=Path,
                        help="the key maps (one journal a set), kept between rehearsals of one snapshot "
                             "(default <dir>/maps)")
    parser.add_argument("--page-size", type=int, default=512)
    parser.add_argument("--reseed", type=int, default=1, help="seed loads after the import on each target")
    parser.add_argument("--load", type=Path, action="append", default=[], metavar="FILE",
                        help="a data file loaded into the targets after the seed, before the sets: what the sets' "
                             "rows name that no set brings (java-copy imports the master data that kept its shape); "
                             "repeatable")
    parser.add_argument("--keep", action="store_true",
                        help="keep the source copy and its settings (source/, source.json) at the end")
    return parser.parse_args()


def private_file(path):
    if path.stat().st_mode & 0o077:
        sys.exit(f"{path}: give the settings file mode 0600")
    return path.read_text()


def read_settings(args):
    """The file's settings, each one it leaves out from the environment."""
    found = {}
    if args.settings:
        text = private_file(args.settings)
        try:
            found = json.loads(text)
        except json.JSONDecodeError:
            for line in text.splitlines():
                line = line.strip()
                if line and not line.startswith("#") and "=" in line:
                    name, value = line.split("=", 1)
                    found[name.strip().removeprefix("export ").strip()] = value.strip().strip("'\"")
            # a NAME=value file uses the environment's names
            found = {**{k: found[v] for k, v in SETTINGS.items() if v in found},
                     **({"crypt": {k: found[v] for k, v in CRYPT.items() if v in found}}
                        if CRYPT["pass"] in found else {})}
    settings = {k: str(found[k]) if k in found else os.environ.get(v, "") for k, v in SETTINGS.items()}
    crypt = found.get("crypt") or ({k: os.environ.get(v, "") for k, v in CRYPT.items()}
                                   if os.environ.get(CRYPT["pass"]) else None)
    if crypt:
        crypt = {k: str(crypt.get(k) or CRYPT_DEFAULTS.get(k, "")) for k in CRYPT}
        crypt["iterations"] = int(crypt["iterations"])
    settings["crypt"] = crypt
    return settings


def du(*paths):
    """The space the files under the paths take on disk, in bytes."""
    total = 0
    for top in paths:
        for base, _, files in os.walk(top):
            for name in files:
                try:
                    total += os.lstat(os.path.join(base, name)).st_blocks * 512
                except OSError:
                    pass
    return total


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def passfile_field(value):
    return value.replace("\\", "\\\\").replace(":", "\\:")


def schema_columns(sql):
    """Each table's columns in a schema-only dump's text."""
    found = {}
    for name, body in re.findall(r"CREATE TABLE public\.(\w+) \((.*?)\n\);", sql, re.S):
        found[name] = [line.split()[0].strip('"') for line in body.strip().splitlines()
                       if line.strip() and not line.strip().startswith(("CONSTRAINT", "PRIMARY", "UNIQUE"))]
    return found


class Rehearsal:
    def __init__(self, args):
        self.args = args
        self.binary = args.binary.resolve()
        build.check(self.binary, ROOT)
        stamp = datetime.now(timezone.utc).strftime("%Y%m%d-%H%M%S")
        self.work = (args.dir or ROOT / "target/import-rehearsal" / stamp).resolve()
        self.work.mkdir(parents=True, exist_ok=False)
        self.maps = (args.maps or self.work / "maps").resolve()
        self.maps.mkdir(parents=True, exist_ok=True)
        pg, = (ROOT / "runtime/install/postgres").glob("*/bin/pg_restore")
        self.pg = pg.parent
        self.times = {}
        self.space = {"peak": 0}
        self.failures = []
        self.model = target_model(self.components())
        self.started = time.monotonic()
        self.result = {"work": str(self.work)}
        self.source_data = self.work / "source"
        self.targets = {}
        print(self.work, flush=True)

    # ---------- timing, space and the single-user queries ----------

    def timed(self, name, fn, *args, **kw):
        start = time.monotonic()
        try:
            return fn(*args, **kw)
        finally:
            self.times[name] = round(time.monotonic() - start, 3)
            print(f"{name}: {self.times[name]} s", flush=True)

    def measure_space(self):
        parts = {"source": du(self.source_data), "maps": du(self.maps)}
        for name, runtime in self.targets.items():
            parts[name] = du(runtime / "db")
        total = sum(parts.values())
        for name, size in parts.items():
            self.space[name] = max(self.space.get(name, 0), size)
        self.space["peak"] = max(self.space["peak"], total)

    def postgres(self, data, database, text):
        return subprocess.run([self.pg / "postgres", "--single", "-j", "-D", data, database], input=text, text=True,
                              capture_output=True)

    def single(self, data, database, queries):
        """Each labelled query's JSON on a stopped cluster, in PostgreSQL's single-user mode; a query that fails gives
        {"error": ...} and the others go on."""
        statements = ["SET timezone='UTC'"]
        for label, sql in queries:
            safe = label.replace("'", "''")
            statements.append(f"""DO $rehearsal$ BEGIN RAISE LOG 'DATA %', json_build_array('{safe}', ({sql}));
                EXCEPTION WHEN others THEN RAISE LOG 'DATA %', json_build_array('{safe}',
                    json_build_object('error', SQLERRM)); END $rehearsal$""")
        process = self.postgres(data, database, "".join(s.strip() + ";\n\n" for s in statements))
        if process.returncode:
            raise RuntimeError(process.stderr[-3000:])
        rows = [json.loads(line.split("DATA ", 1)[1]) for line in process.stderr.splitlines() if "LOG:  DATA " in line]
        return {label: value for label, value in rows}

    def digests(self, data, database, stamps):
        """Each table's row count and an order-independent digest of its rows in constant memory: the sums of two
        64-bit parts of each row's md5. Every column counts but those OWN_COLUMNS names, and, without `stamps`, STAMPS;
        OWN_ROWS and the runtime entities' tables are left out, and a sealed column counts by whether it holds a value
        (target_model)."""
        own = json.dumps({t: c + ([] if stamps else STAMPS) for t, c in OWN_COLUMNS.items()})
        default = json.dumps([] if stamps else STAMPS)
        rows = json.dumps(OWN_ROWS)
        sealed, runtime = self.model
        sealed, runtime = json.dumps(sealed), json.dumps(runtime)
        sql = f"""DO $rehearsal$ DECLARE r record; n bigint; a numeric; b numeric; drop_cols text[]; seal_cols text[];
            cond text; own jsonb := '{own}'; rows jsonb := $j${rows}$j$; sealed jsonb := $j${sealed}$j$;
            runtime jsonb := $j${runtime}$j$; BEGIN
            FOR r IN SELECT schemaname, tablename FROM pg_tables
                WHERE schemaname NOT IN ('pg_catalog', 'information_schema') ORDER BY 1, 2 LOOP
              CONTINUE WHEN runtime ? r.tablename;
              drop_cols := ARRAY(SELECT jsonb_array_elements_text(coalesce(own -> r.tablename, '{default}'::jsonb)));
              seal_cols := ARRAY(SELECT jsonb_array_elements_text(coalesce(sealed -> r.tablename, '[]'::jsonb)));
              drop_cols := drop_cols || seal_cols;
              cond := coalesce(rows ->> r.tablename, 'true');
              EXECUTE format('SELECT count(*), coalesce(sum((''x'' || substr(h, 1, 16))::bit(64)::bigint::numeric), 0),
                  coalesce(sum((''x'' || substr(h, 17, 16))::bit(64)::bigint::numeric), 0)
                FROM (SELECT md5(((to_jsonb(t) - $1) || (SELECT coalesce(jsonb_object_agg(c, (to_jsonb(t) ->> c)
                  IS NOT NULL), ''{{}}''::jsonb) FROM unnest($2) c))::text) AS h FROM %I.%I t WHERE %s) s',
                r.schemaname, r.tablename, cond) USING drop_cols, seal_cols INTO n, a, b;
              RAISE LOG 'DATA %', json_build_array(r.schemaname || '.' || r.tablename, n, a::text || ':' || b::text);
            END LOOP; END $rehearsal$"""
        process = self.postgres(data, database, "SET timezone='UTC';\n\n" + sql + ";\n\n")
        if process.returncode or re.search(r"ERROR:|FATAL:", process.stderr):
            raise RuntimeError(process.stderr[-3000:])
        found = [json.loads(line.split("DATA ", 1)[1]) for line in process.stderr.splitlines() if "LOG:  DATA " in line]
        return {name: [count, digest] for name, count, digest in found}

    def databases(self, data):
        found = self.single(data, "postgres", [("names", "SELECT json_agg(datname ORDER BY datname) FROM pg_database "
                                                         "WHERE NOT datistemplate AND datname <> 'postgres'")])
        return found["names"] or []

    def target_digests(self, runtime, stamps=True):
        data = runtime / "db/embedded/data"
        return {db: self.digests(data, db, stamps) for db in self.databases(data)}

    # ---------- the frozen source ----------

    def freeze(self):
        """The source as a custom-format dump, its SHA-256 (with the fixtures') the snapshot's identity."""
        args = self.args
        # the frozen instant is taken before the dump starts: no row of the dump is later than it
        self.frozen_at = int(time.time() * 1000)
        if args.dump:
            shutil.copy(args.dump, self.work / "source.dump")
            self.settings = read_settings(args)
            self.result["source"] = {"dump": str(args.dump.resolve())}
            self.frozen_at = int(args.dump.stat().st_mtime * 1000)
        elif args.empty_schema:
            subprocess.run([sys.executable, HERE / "JavaSchema.py", args.empty_schema], check=True)
            shutil.copy(ROOT / "target/data-model/java/source.dump", self.work / "source.dump")
            self.settings = read_settings(args) if args.settings else {k: "" for k in SETTINGS} | {"crypt": None}
            for zone in ("time_zone", "server_time_zone"):
                self.settings[zone] = self.settings[zone] or "UTC"
            self.result["source"] = {"empty_schema": str(args.empty_schema)}
        else:
            self.settings = read_settings(args)
            missing = [k for k in ("host", "database", "user", "time_zone", "server_time_zone") if not self.settings[k]]
            if missing:
                sys.exit("The source settings must give " + ", ".join(missing) +
                         " (docs/tools/Database.md, The import rehearsal)")
            self.dump_source()
        for zone in ("time_zone", "server_time_zone"):
            if not self.settings[zone]:
                sys.exit(f"The source settings must give {zone} (docs/tools/Database.md, The import rehearsal)")
        dumped = sha256(self.work / "source.dump")
        self.fixtures = [(str(f), f.read_text()) for f in args.fixture]
        self.snapshot = dumped if not self.fixtures else hashlib.sha256(
            (dumped + "".join(text for _, text in self.fixtures)).encode()).hexdigest()
        self.result["source"].update(snapshot=self.snapshot, dump_sha256=dumped,
                                     dump_bytes=(self.work / "source.dump").stat().st_size,
                                     fixtures=[name for name, _ in self.fixtures],
                                     time_zone=self.settings["time_zone"],
                                     server_time_zone=self.settings["server_time_zone"], frozen_at=self.frozen_at)

    def dump_source(self):
        """pg_dump of the settings' database: TLS as libpq is told (verify-full unless the host is this machine), the
        password from a private passfile, never the environment or the command line."""
        s = self.settings
        port = s["port"] or "5432"
        env = {k: v for k, v in os.environ.items() if not k.startswith("PG") or k.startswith(LIBPQ_KEPT)}
        env.update(PGHOST=s["host"], PGDATABASE=s["database"], PGUSER=s["user"], PGPORT=port)
        if s["ssl_mode"]:
            env["PGSSLMODE"] = s["ssl_mode"]
        elif s["host"] not in LOOPBACK and not s["host"].startswith("/") and "PGSSLMODE" not in env:
            env["PGSSLMODE"] = "verify-full"
        if s["ssl_root_cert"]:
            env["PGSSLROOTCERT"] = s["ssl_root_cert"]
        passfile = self.work / "pgpass"
        if s["password"]:
            fd = os.open(passfile, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
            with os.fdopen(fd, "w") as stream:
                stream.write(":".join(passfile_field(v) for v in (s["host"], port, s["database"], s["user"],
                                                                  s["password"])) + "\n")
            env["PGPASSFILE"] = str(passfile)
        elif os.environ.get("PGPASSFILE"):
            env["PGPASSFILE"] = os.environ["PGPASSFILE"]
        log = self.work / "dump.log"
        try:
            with log.open("w") as stream:
                done = subprocess.run([self.pg / "pg_dump", "-Fc", "--no-owner", "--no-privileges",
                                       "-f", self.work / "source.dump"], env=env, stdout=stream,
                                      stderr=subprocess.STDOUT)
        finally:
            passfile.unlink(missing_ok=True)
        if done.returncode:
            sys.exit(f"pg_dump of the source failed: {log}")
        self.result["source"] = {"host": s["host"], "port": port, "database": s["database"], "user": s["user"],
                                 "ssl_mode": env.get("PGSSLMODE", "libpq's default")}

    def restore(self):
        """A private, read-only copy of the frozen source on a loopback port, for the importer to read."""
        superuser = secrets.token_hex(20)
        subprocess.run([self.pg / "initdb", "-D", self.source_data, "-A", "scram-sha-256", "--pwfile=/dev/stdin",
                        "--locale=C", "-E", "UTF8", "-U", "postgres"],
                       input=superuser + "\n", text=True, stdout=subprocess.DEVNULL, check=True)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            self.port = sock.getsockname()[1]
        # The tables first, in single-user mode, without the columns' attribute options: a server's extension may give
        # its own (pg_attver), which this one refuses, and with it the whole table. They only tune the planner.
        pre = subprocess.run([self.pg / "pg_restore", "--section=pre-data", "--no-owner", "--no-privileges", "-f", "-",
                              self.work / "source.dump"], capture_output=True, text=True, check=True).stdout
        options = re.compile(r"^ALTER TABLE ONLY \S+ ALTER COLUMN \S+ SET \(.*\);$|^\\(un)?restrict ")
        kept = [line for line in pre.splitlines() if not options.match(line)]
        self.result["source"]["attribute_options_dropped"] = len(pre.splitlines()) - len(kept)
        schema = self.postgres(self.source_data, "postgres", "\n".join(kept) + "\n\n")
        (self.work / "restore-schema.log").write_text(schema.stderr)
        refused = [line for line in schema.stderr.splitlines() if "ERROR:" in line]
        self.result["source"]["schema_errors"] = refused[:20]
        if schema.returncode or refused:
            sys.exit(f"the source's tables could not be made: {self.work / 'restore-schema.log'}")
        self.start_source(read_only=False)
        env = {k: v for k, v in os.environ.items() if not k.startswith("PG")}
        env.update(PGHOST="127.0.0.1", PGPORT=str(self.port), PGUSER="postgres", PGPASSWORD=superuser)
        log = self.work / "restore.log"
        with log.open("w") as stream:
            done = subprocess.run([self.pg / "pg_restore", "--section=data", "--section=post-data", "--no-owner",
                                   "--no-privileges", "-d", "postgres", self.work / "source.dump"], env=env,
                                  stdout=stream, stderr=subprocess.STDOUT)
        text = log.read_text()
        ignored = re.search(r"errors ignored on restore: (\d+)", text)
        self.result["source"]["restore_errors_ignored"] = int(ignored.group(1)) if ignored else 0
        self.stop_source()
        if done.returncode or ignored:
            sys.exit(f"pg_restore of the source failed: {log}")
        for name, sql in self.fixtures:
            loaded = self.postgres(self.source_data, "postgres", sql.rstrip().rstrip(";") + ";\n\n")
            if loaded.returncode or "ERROR:" in loaded.stderr:
                sys.exit(f"the fixture {name} did not load: {loaded.stderr[-1500:]}")
        self.reader = secrets.token_hex(20)
        subprocess.run([self.pg / "postgres", "--single", "-j", "-D", self.source_data, "postgres"],
                       input=f"CREATE ROLE snapshot_reader LOGIN PASSWORD '{self.reader}';\n\n"
                             "GRANT USAGE ON SCHEMA public TO snapshot_reader;\n\n"
                             "GRANT SELECT ON ALL TABLES IN SCHEMA public TO snapshot_reader;\n\n",
                       text=True, capture_output=True, check=True)
        config = {"snapshot": self.snapshot, "db_type": "postgres", "host": "127.0.0.1", "port": self.port,
                  "database": "postgres", "user": "snapshot_reader", "password": self.reader,
                  "time_zone": self.settings["time_zone"], "server_time_zone": self.settings["server_time_zone"]}
        if self.settings["crypt"]:
            config["crypt"] = self.settings["crypt"]
        # Java's password hash type, when it is not its default SHA-256
        if self.settings["password_hash_type"]:
            config["password_hash_type"] = self.settings["password_hash_type"]
        self.config = self.work / "source.json"
        fd = os.open(self.config, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, "w") as stream:
            stream.write(json.dumps(config))

    def start_source(self, read_only=True):
        options = f"-h 127.0.0.1 -p {self.port} -c unix_socket_directories=''"
        if read_only:
            options += " -c default_transaction_read_only=on"
        subprocess.run([self.pg / "pg_ctl", "-D", self.source_data, "-l", self.work / "source.log", "-o", options,
                        "-w", "start"], check=True, stdout=subprocess.DEVNULL)

    def stop_source(self):
        subprocess.run([self.pg / "pg_ctl", "-D", self.source_data, "-w", "stop"], check=False,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def extensions(self, columns):
        """The source's columns against the stock Java schema's (JavaSchema.py, target/data-model/java): a site's own
        fields (extensions), and stock fields the source lacks (another Java version)."""
        stock_dump = ROOT / "target/data-model/java/source.dump"
        if "empty_schema" in self.result["source"]:
            return {"compared": "the source is the stock schema"}
        if not stock_dump.is_file() or not isinstance(columns, dict):
            return {"compared": "no stock Java schema (python3 scripts/data-model/JavaSchema.py ../moqui)"}
        stock = schema_columns(subprocess.run([self.pg / "pg_restore", "-s", "-f", "-", stock_dump],
                                              capture_output=True, text=True, check=True).stdout)
        extra = {t: sorted(set(c) - set(stock[t])) for t, c in columns.items() if t in stock and set(c) - set(stock[t])}
        lacking = {t: sorted(set(stock[t]) - set(c)) for t, c in columns.items()
                   if t in stock and set(stock[t]) - set(c)}
        return {"compared": str(stock_dump), "site_tables": sorted(set(columns) - set(stock)),
                "extra_columns": extra, "missing_columns": lacking}

    # ---------- the targets ----------

    def components(self):
        if self.args.components:
            return [c.strip() for c in self.args.components.split(",") if c.strip()]
        found = ["base", "dev"]
        found += ["addon/" + d.name for d in sorted((ROOT / "runtime/components/addon").iterdir())
                  if (d / "component.xml").is_file()]
        return found

    def run(self, runtime, name, *command, stdin=b""):
        log = runtime / "logs" / (name + ".log")
        log.parent.mkdir(exist_ok=True)
        env = {k: v for k, v in os.environ.items() if not k.lower().startswith("moqui_")}
        env.update(MOQUI_RUNTIME=str(runtime), MOQUI_SHARED_RUNTIME="off",
                   moqui_conf__user_facade__login__history_store="false")
        # the import opens Java's encrypted fields, whose formats a server refuses by default
        if self.settings["crypt"]:
            env["moqui_conf__entity_facade__crypt_read_java"] = "true"
        start = time.monotonic()
        with log.open("wb") as stream:
            done = subprocess.run([self.binary, *command], env=env, input=stdin, stdout=stream,
                                  stderr=subprocess.STDOUT, check=False)
        seconds = round(time.monotonic() - start, 3)
        print(runtime.name, name, done.returncode, seconds, flush=True)
        return done.returncode, log.read_text(errors="replace"), seconds, log

    def runtime(self, name):
        runtime = self.work / name
        comps = runtime / "components"
        comps.mkdir(parents=True)
        for component in self.components():
            source = ROOT / "runtime/components" / component
            if not source.exists():
                sys.exit(f"no component {component} in runtime/components")
            (comps / component).parent.mkdir(parents=True, exist_ok=True)
            (comps / component).symlink_to(source)
        shutil.copy(ROOT / "runtime/components/components.xml", comps)
        shutil.copytree(ROOT / "runtime/conf", runtime / "conf")
        return runtime

    def make_target(self, name, operator):
        runtime = self.runtime(name)
        steps = [("seed", ["load", "types=seed,seed-initial,install"]),
                 ("operator", ["load", "location=" + str(operator)])]
        steps += [(f"load-{i}", ["load", "location=" + str(f.resolve())]) for i, f in enumerate(self.args.load)]
        for step, command in steps:
            code, text, seconds, log = self.run(runtime, step, *command)
            self.times[f"{name}/{step}"] = seconds
            if code or " ERROR " in text:
                sys.exit(f"{name}: {step} failed: {log}")
        return runtime

    def copy_target(self, name, seeded):
        """A second target holding the first's seeded database, stamps and all, with its seal: the moqui database is
        made again from itself as a template, so it has a new oid, and the importer's target id (system identifier and
        database oid) is its own."""
        runtime = self.runtime(name)
        shutil.copytree(seeded / "db", runtime / "db", symlinks=True,
                        ignore=shutil.ignore_patterns("postmaster.pid", ".snapshot-lock", "*.lock"))
        data = runtime / "db/embedded/data"
        owner = self.single(data, "postgres", [("owner", "SELECT pg_get_userbyid(datdba) FROM pg_database "
                                                         "WHERE datname = 'moqui'")])["owner"]
        owner = owner.replace('"', '""')
        made = self.postgres(data, "postgres", "ALTER DATABASE moqui RENAME TO moqui_seeded;\n\n"
                                               f'CREATE DATABASE moqui TEMPLATE moqui_seeded OWNER "{owner}";\n\n'
                                               "DROP DATABASE moqui_seeded;\n\n")
        if made.returncode or "ERROR:" in made.stderr:
            sys.exit(f"{name}: the copy of the seeded database failed: {made.stderr[-1500:]}")
        return runtime

    def operator(self):
        self.password = secrets.token_hex(20)
        operator = self.work / "operator.xml"
        # A synthetic operator of the disposable targets: ADMIN, ADMIN_ADV for its DATABASE_ADMIN (a template, as an email
        # template's subject or a remote's URL, is written only by one who has it), and every entity for the sets to
        # write and read.
        operator.write_text(f"""<entity-facade-xml type="install">
    <moqui.security.UserAccount userId="IMPORT_OPERATOR" username="operator" userFullName="Import operator"
        currentPassword="{hashlib.sha1(self.password.encode()).hexdigest()}" passwordHashType="SHA" locale="en_US" timeZone="UTC"/>
    <moqui.security.UserGroupMember userGroupMemberId="RehearsalOperator" userGroupId="ADMIN" userId="IMPORT_OPERATOR" fromDate="1265184000000"/>
    <moqui.security.UserGroupMember userGroupMemberId="RehearsalOperatorAdv" userGroupId="ADMIN_ADV" userId="IMPORT_OPERATOR" fromDate="1265184000000"/>
    <moqui.security.UserGroup userGroupId="ImportMapping" description="Offline mapping operator"/>
    <moqui.security.UserGroupMember userGroupMemberId="RehearsalOperatorScope" userGroupId="ImportMapping" userId="IMPORT_OPERATOR" fromDate="1265184000000"/>
    <moqui.security.ArtifactGroup artifactGroupId="RehearsalEntities" description="Every entity, for the import rehearsal"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="RehearsalEntities" artifactTypeEnumId="AT_ENTITY" nameIsPattern="Y" inheritAuthz="N" artifactName=".*"/>
    <moqui.security.ArtifactAuthz artifactAuthzId="RehearsalAll" userGroupId="ImportMapping" artifactGroupId="RehearsalEntities" authzTypeEnumId="AUTHZT_ALLOW" authzActionEnumId="AUTHZA_ALL"/>
</entity-facade-xml>""")
        return operator

    # ---------- the sets ----------

    def registry(self):
        """The sets in the registry's order (registry.rs SETS), each that the binary knows with its options."""
        source = (ROOT / "crates/moqui-tools/src/etl/snapshot/registry.rs").read_text()
        block = source[source.index("pub static SETS"):]
        names = re.findall(r'set\(\s*"(java-[a-z-]+)"', block)
        help_text = subprocess.run([self.binary, "help", "import-snapshot"], capture_output=True, text=True).stdout
        lines = {name: next((line for line in help_text.splitlines() if line.startswith("  " + name)), None)
                 for name in names}
        wanted = [s.strip() for s in self.args.sets.split(",") if s.strip()]
        for name in wanted:
            if name not in names:
                sys.exit(f"no set {name}")
        # every set of the registry, or each one --sets names, must be in the binary
        unknown = [n for n, line in lines.items() if line is None and (not wanted or n in wanted)]
        if unknown:
            sys.exit(f"{self.binary} does not have the sets {unknown}: build it from this tree")
        sets = []
        for name in names:
            if name in NOT_A_SOURCE or (wanted and name not in wanted):
                continue
            line = lines[name]
            sets.append({"name": name, "owner_as_of": "--owner-as-of" in line, "key_maps": "--key-maps" in line,
                         "content_index": "--content-index" in line})
        return sets

    def import_args(self, entry, create):
        journal = self.maps / (entry["name"] + ".db")
        args = ["import-snapshot", "--set", entry["name"], "--source", self.config, "--snapshot", self.snapshot,
                "--journal", journal, "--operator", "operator", "--page-size", str(self.args.page_size)]
        if entry["owner_as_of"]:
            args += ["--owner-as-of", str(self.settings["owner_as_of"] or self.frozen_at)]
        if entry["key_maps"]:
            args += ["--key-maps", self.maps]
        if entry["content_index"] and self.settings["content_index"]:
            args += ["--content-index", self.settings["content_index"]]
        if create and not journal.exists():
            args.append("--create")
        return [str(a) for a in args]

    @staticmethod
    def state(code, text):
        if "Requested interruption" in text:
            return "interrupted"
        if code == 0:
            return "complete"
        if "Incomplete snapshot import" in text:
            return "incomplete"
        return "error"

    @staticmethod
    def message(text):
        """The command's own message: the last line that is not a log line."""
        return next((line for line in reversed(text.splitlines())
                     if line.strip() and not re.match(r"\d{4}-\d\d-\d\d ", line)), text[-300:]).strip()[:500]

    def import_all(self, name, sets, resume):
        runtime = self.targets[name]
        runs = {}
        stdin = self.password.encode()
        for entry in sets:
            set_name = entry["name"]
            record = {}
            if resume:
                code, text, seconds, log = self.run(runtime, "interrupt-" + set_name,
                                                    *self.import_args(entry, True), "--interrupt-after-page", "1",
                                                    stdin=stdin)
                record["interrupt"] = {"state": self.state(code, text), "seconds": seconds}
                if record["interrupt"]["state"] == "error":
                    record["interrupt"]["error"] = self.message(text)
                    self.failures.append(f"{name} {set_name} (interrupted run): {record['interrupt']['error']}")
            code, text, seconds, log = self.run(runtime, "import-" + set_name, *self.import_args(entry, True),
                                                stdin=stdin)
            record["run"] = {"state": self.state(code, text), "seconds": seconds, "log": str(log)}
            zone = next((line for line in text.splitlines() if line.startswith("time zone: ")), None)
            if zone:
                record["run"]["zone"] = zone
            if record["run"]["state"] in ("error", "interrupted"):
                record["run"]["error"] = self.message(text)
                self.failures.append(f"{name} {set_name}: {record['run']['error']}")
            runs[set_name] = record
            self.measure_space()
        return runs

    def target_id(self, runtime):
        found = self.single(runtime / "db/embedded/data", "moqui", [
            ("id", "SELECT system_identifier::text || ':' || d.oid::text FROM pg_control_system() "
                   "CROSS JOIN pg_database d WHERE d.datname = current_database()")])
        return found["id"]

    # ---------- reconciliation ----------

    SOURCE_TABLES = """SELECT json_agg(json_build_array(tablename,
        (xpath('/row/c/text()', query_to_xml(format('SELECT count(*) AS c FROM %I.%I', schemaname, tablename),
            false, true, '')))[1]::text::bigint) ORDER BY tablename)
        FROM pg_tables WHERE schemaname = 'public'"""
    SOURCE_COLUMNS = """SELECT json_object_agg(table_name, cols) FROM (SELECT table_name::text,
        json_agg(column_name::text ORDER BY ordinal_position) cols FROM information_schema.columns
        WHERE table_schema = 'public' GROUP BY 1) s"""

    # The same projections on the source and on each target (the columns Java and MR share).
    RECONCILE = [
        ("history", """SELECT json_build_object('rows', count(*), 'entities', count(DISTINCT changed_entity_name))
            FROM entity_audit_log"""),
        ("members", """SELECT coalesce(json_object_agg(user_group_id, n), '{}') FROM (SELECT user_group_id, count(*) n
            FROM user_group_member WHERE thru_date IS NULL OR thru_date > now() GROUP BY 1) s"""),
        ("permissions", """SELECT coalesce(json_object_agg(user_group_id, n), '{}') FROM (SELECT user_group_id,
            count(*) n FROM user_group_permission WHERE thru_date IS NULL OR thru_date > now() GROUP BY 1) s"""),
        ("accounts", """SELECT json_build_object('rows', count(*), 'disabled', count(*) FILTER (WHERE disabled = 'Y'))
            FROM user_account"""),
        ("ledger", """SELECT coalesce(json_object_agg(org, json_build_array(trans, debits, credits)), '{}') FROM (
            SELECT coalesce(t.organization_party_id, '-') org, count(DISTINCT t.acctg_trans_id) trans,
                sum(e.amount) FILTER (WHERE e.debit_credit_flag = 'D') debits,
                sum(e.amount) FILTER (WHERE e.debit_credit_flag = 'C') credits
            FROM acctg_trans t JOIN acctg_trans_entry e ON e.acctg_trans_id = t.acctg_trans_id
            WHERE t.is_posted = 'Y' GROUP BY 1) s"""),
        ("invoices", """SELECT coalesce(json_object_agg(cur, json_build_array(n, total, unpaid)), '{}') FROM (
            SELECT coalesce(currency_uom_id, '-') cur, count(*) n, sum(invoice_total) total, sum(unpaid_total) unpaid
            FROM invoice GROUP BY 1) s"""),
        ("payments", """SELECT coalesce(json_object_agg(cur, json_build_array(n, amount, unapplied)), '{}') FROM (
            SELECT coalesce(amount_uom_id, '-') cur, count(*) n, sum(amount) amount, sum(unapplied_total) unapplied
            FROM payment GROUP BY 1) s"""),
    ]
    # Java's sides of an invoice and a payment by its internal organizations (MR keeps them as books).
    SOURCE_BOOKS = [
        ("invoice_books", """SELECT coalesce(json_object_agg(org || ' ' || side, json_build_array(n, unpaid)), '{}')
            FROM (SELECT org, side, count(*) n, sum(unpaid_total) unpaid FROM (
                SELECT from_party_id org, 'receivable' side, unpaid_total FROM invoice
                UNION ALL SELECT to_party_id, 'payable', unpaid_total FROM invoice) i
            WHERE org IN (SELECT party_id FROM party_role WHERE role_type_id = 'OrgInternal') GROUP BY 1, 2) s"""),
        ("payment_books", """SELECT coalesce(json_object_agg(org || ' ' || side, json_build_array(n, unapplied)),
            '{}') FROM (SELECT org, side, count(*) n, sum(unapplied_total) unapplied FROM (
                SELECT to_party_id org, 'in' side, unapplied_total FROM payment
                UNION ALL SELECT from_party_id, 'out', unapplied_total FROM payment) p
            WHERE org IN (SELECT party_id FROM party_role WHERE role_type_id = 'OrgInternal') GROUP BY 1, 2) s"""),
    ]
    TARGET_BOOKS = [
        ("invoice_books", """SELECT coalesce(json_object_agg(org || ' ' || side, json_build_array(n, unpaid)), '{}')
            FROM (SELECT b.organization_party_id org, b.direction side, count(*) n, sum(i.unpaid_total) unpaid
            FROM invoice_organization b JOIN invoice i ON i.invoice_id = b.invoice_id GROUP BY 1, 2) s"""),
        ("payment_books", """SELECT coalesce(json_object_agg(org || ' ' || side, json_build_array(n, unapplied)),
            '{}') FROM (SELECT b.organization_party_id org, b.direction side, count(*) n,
                sum(p.unapplied_total) unapplied
            FROM payment_organization b JOIN payment p ON p.payment_id = b.payment_id GROUP BY 1, 2) s"""),
    ]

    def journals(self):
        """Each set's outcomes by target, mapping and state, with the reasons of what is not written or excluded,
        and each mapping's source table (the journal's plan)."""
        found = {}
        for journal in sorted(self.maps.glob("*.db")):
            with sqlite3.connect(journal) as db:
                plan = json.loads(db.execute("SELECT plan FROM manifest").fetchone()[0])
                tables = {entry[0]: entry[2] for entry in plan[2]}
                counts = db.execute("SELECT target, mapping, state, count(*) FROM outcome GROUP BY 1, 2, 3").fetchall()
                reasons = db.execute("""SELECT target, mapping, state, coalesce(reason, ''), count(*) FROM outcome
                    WHERE state NOT IN ('written', 'excluded') GROUP BY 1, 2, 3, 4 ORDER BY 5 DESC""").fetchall()
                keys = db.execute("SELECT count(*) FROM etl_key_map").fetchone()[0]
            # a blocked row's reason names the row it waits for: counted by the mapping of that row
            merged = {}
            for target, mapping, state, reason, n in reasons:
                if reason.startswith("[\""):
                    try:
                        reason = "waits for " + json.loads(reason)[0]
                    except (ValueError, IndexError):
                        pass
                key = (target, mapping, state, reason)
                merged[key] = merged.get(key, 0) + n
            reasons = sorted(([*k, n] for k, n in merged.items()), key=lambda r: -r[4])
            found[journal.stem] = {"tables": tables, "counts": counts, "reasons": reasons, "keys": keys,
                                   "bytes": journal.stat().st_size}
        return found

    @staticmethod
    def is_route(table, mapping):
        # as audit.rs is_route has it: the mapping that says where a table's rows went
        return (mapping == table or (table == "party_content" and mapping == "party_slots")
                or (table == "work_effort_assoc" and mapping == "work_effort_recurrence_instance")
                or (table != "order_header" and mapping.startswith(table + "_seller_")))

    def not_interrupted(self, sets, runs, rows):
        """The sets with more than a page of a source table that their interrupted run did not interrupt."""
        found = []
        journals = {}
        for journal in self.maps.glob("*.db"):
            with sqlite3.connect(journal) as db:
                journals[journal.stem] = {e[2] for e in json.loads(db.execute("SELECT plan FROM manifest")
                                                                   .fetchone()[0])[2]}
        for entry in sets:
            most = max((rows.get(t, 0) for t in journals.get(entry["name"], ())), default=0)
            state = runs["resumed"].get(entry["name"], {}).get("interrupt", {}).get("state")
            if most > self.args.page_size and state != "interrupted":
                found.append({"set": entry["name"], "rows": most, "interrupt": state})
        return found

    # ---------- the whole run ----------

    def main(self):
        sets = self.registry()
        self.result["sets"] = [s["name"] for s in sets]
        try:
            return self.rehearse(sets)
        finally:
            self.stop_source()
            if not self.args.keep:
                (self.work / "source.json").unlink(missing_ok=True)
                shutil.rmtree(self.source_data, ignore_errors=True)

    def rehearse(self, sets):
        self.timed("freeze", self.freeze)
        self.timed("restore", self.restore)
        found = self.single(self.source_data, "postgres", [("tables", self.SOURCE_TABLES),
                                                           ("columns", self.SOURCE_COLUMNS)])
        tables = found["tables"] or []
        rows = dict(tables)
        extensions = self.extensions(found["columns"])
        source = self.single(self.source_data, "postgres", self.RECONCILE + self.SOURCE_BOOKS)
        operator = self.operator()
        self.targets["resumed"] = self.timed("resumed/target", self.make_target, "resumed", operator)
        self.targets["straight"] = self.timed("straight/target", self.copy_target, "straight", self.targets["resumed"])
        seeded = self.single(self.targets["resumed"] / "db/embedded/data", "moqui", self.RECONCILE + self.TARGET_BOOKS)
        baseline = {name: self.timed(f"{name}/digest-seed", self.target_digests, rt)
                    for name, rt in self.targets.items()}
        if baseline["resumed"] != baseline["straight"]:
            self.failures.append("the copied target does not hold the seeded one's rows")
        ids = {name: self.target_id(rt) for name, rt in self.targets.items()}
        if ids["resumed"] == ids["straight"]:
            self.failures.append(f"the two targets have one target id {ids['resumed']}")
        self.measure_space()
        self.start_source()
        try:
            runs = {"resumed": self.timed("resumed/import", self.import_all, "resumed", sets, True),
                    "straight": self.timed("straight/import", self.import_all, "straight", sets, False)}
        finally:
            self.stop_source()
        after = {name: self.timed(f"{name}/digest-import", self.target_digests, rt)
                 for name, rt in self.targets.items()}
        changed_by_seed = {}
        for name, runtime in self.targets.items():
            if not self.args.reseed:
                continue
            before = self.target_digests(runtime, stamps=False)
            for i in range(self.args.reseed):
                code, text, seconds, log = self.run(runtime, f"reseed-{i}", "load", "types=seed")
                self.times[f"{name}/reseed-{i}"] = seconds
                if code or " ERROR " in text:
                    self.failures.append(f"{name} reseed-{i}: {log}")
            reseeded = self.timed(f"{name}/digest-reseed", self.target_digests, runtime, False)
            changed_by_seed[name] = sorted(f"{db}:{t}" for db, digests in before.items() for t, v in digests.items()
                                           if reseeded.get(db, {}).get(t) != v)
        reconciled = {name: self.single(rt / "db/embedded/data", "moqui", self.RECONCILE + self.TARGET_BOOKS)
                      for name, rt in self.targets.items()}
        self.times["total"] = round(time.monotonic() - self.started, 3)
        journals = self.journals()
        comparison = self.compare(baseline["resumed"], after)
        missed = self.not_interrupted(sets, runs, rows)
        disposition = self.dispositions(tables, journals, ids["straight"], [s["name"] for s in sets])
        self.result.update(times=self.times, space=self.space, runs=runs, targets=ids, comparison=comparison,
                           changed_by_seed=changed_by_seed, failures=self.failures, not_interrupted=missed,
                           extensions=extensions,
                           reconciliation={"source": source, "seeded": seeded, "imported": reconciled},
                           journals=journals, dispositions=disposition)
        (self.work / "result.json").write_text(json.dumps(self.result, indent=1, default=str) + "\n")
        self.write_report(sets, runs, journals, ids, comparison, changed_by_seed, source, seeded, reconciled,
                          disposition, missed, extensions)
        print(f"report: {self.work / 'report.md'}")
        ok = not self.failures and not comparison["differs"]
        print("PASS" if ok else "FAIL: " + "; ".join(self.failures + [f"targets differ: {comparison['differs']}"]))
        return 0 if ok else 1

    @staticmethod
    def compare(baseline, after):
        """The tables the import changed on either target (from the seed both started with), and the tables the two
        targets do not hold alike."""
        changed, differs = set(), []
        for db in sorted(set(after["resumed"]) | set(after["straight"]) | set(baseline)):
            names = set(after["resumed"].get(db, {})) | set(after["straight"].get(db, {}))
            for table in sorted(names):
                values = [after[t].get(db, {}).get(table) for t in ("resumed", "straight")]
                if any(v != baseline.get(db, {}).get(table) for v in values):
                    changed.add(f"{db}:{table}")
                if values[0] != values[1]:
                    differs.append(f"{db}:{table}")
        return {"changed": sorted(changed), "differs": differs}

    def dispositions(self, tables, journals, target, order):
        """Each source table's disposition and, for each set that reads it, the outcomes of its route mapping. A table
        two sets read is taken whole by one (its covering set); the other's exclusions are its own."""
        inventory = {}
        with (HERE / "inventory.tsv").open() as stream:
            for row in csv.DictReader(stream, delimiter="\t"):
                inventory[row["table"]] = row
        routes = {}
        for set_name, journal in journals.items():
            for t, mapping, state, n in journal["counts"]:
                if t != target:
                    continue
                table = journal["tables"].get(mapping, "")
                entry = routes.setdefault(table, {}).setdefault(set_name, {"route": {}, "other": {}})
                part = "route" if self.is_route(table, mapping) else "other"
                entry[part][state] = entry[part].get(state, 0) + n
        found = []
        for name, count in tables:
            how, _, reason = classify(name, count)
            if name not in inventory:
                how, reason = (("review", "not in inventory.tsv: a site table, decide before cutover") if count
                               else ("exclude", "not in inventory.tsv, empty source"))
            by_set = {}
            for set_name in sorted(routes.get(name, {}), key=lambda s: order.index(s) if s in order else len(order)):
                entry = routes[name][set_name]
                accounted = sum(entry["route"].values())
                by_set[set_name] = {"route": entry["route"], "other": entry["other"],
                                    "unaccounted": count - accounted if entry["route"] else None}
            covering = next((s for s, e in by_set.items() if e["unaccounted"] == 0), None)
            routed = [e["unaccounted"] for e in by_set.values() if e["unaccounted"] is not None]
            found.append({"table": name, "rows": count, "disposition": how, "reason": reason, "sets": by_set,
                          "covered_by": covering,
                          "unaccounted": 0 if covering else (min(routed, key=abs) if routed else None)})
        return found

    def write_report(self, sets, runs, journals, ids, comparison, changed_by_seed, source, seeded, reconciled,
                     disposition, missed, extensions):
        out = []
        w = out.append
        src = self.result["source"]
        w(f"# Import rehearsal {datetime.now(timezone.utc).strftime('%Y-%m-%d %H:%M UTC')}\n")
        where = (f"the empty Java schema of {src['empty_schema']}" if "empty_schema" in src else
                 f"the dump {src['dump']}" if "dump" in src else
                 f"{src['user']}@{src['host']}:{src['port']}/{src['database']} (TLS {src['ssl_mode']})")
        fixtures = f", with the rows of {', '.join(src['fixtures'])}" if src["fixtures"] else ""
        w(f"Source: {where}{fixtures}, snapshot `{self.snapshot}` ({src['dump_bytes']:,} bytes dumped, "
          f"{src['restore_errors_ignored']} restore errors ignored), time zones {src['time_zone']} "
          f"(server {src['server_time_zone']}), frozen at {self.frozen_at}. Binary: `{self.binary}`. "
          f"Components: {', '.join(self.components())}. Page size {self.args.page_size}. Work directory: "
          f"`{self.work}` (private).\n")
        w("## Time and space\n")
        resumes = [r["run"]["seconds"] for r in runs["resumed"].values()]
        w("| Measure | Value |\n|---|---:|")
        w(f"| Elapsed, whole rehearsal | {self.times['total']} s |")
        for key in ("freeze", "restore", "resumed/target", "straight/target", "resumed/import", "straight/import"):
            w(f"| {key} | {self.times.get(key, '-')} s |")
        w(f"| Restart time: the resumed runs after each interruption, in all | {round(sum(resumes), 3)} s |")
        w(f"| Restart time, the longest set | {max(resumes, default=0)} s |")
        w(f"| Peak database space, source copy, key maps and both targets | {self.space['peak']:,} bytes |")
        for key in ("source", "maps", "resumed", "straight"):
            w(f"| Peak space, {key} | {self.space.get(key, 0):,} bytes |")
        zones = sorted({r["run"]["zone"] for r in runs["straight"].values() if "zone" in r.get("run", {})})
        w(f"\nThe sets' time zone checks: {'; '.join(zones) or 'none printed'}.")
        w("\n## Sets, in the registry's order\n")
        w("Counts are the straight target's outcomes by state; the resumed target's are compared below.\n")
        w("| Set | Interrupted | Resumed (s) | Straight (s) | Written | Excluded | Failed | Blocked | Pending |")
        w("|---|---|---|---|---:|---:|---:|---:|---:|")
        for entry in sets:
            name = entry["name"]
            r, s = runs["resumed"].get(name, {}), runs["straight"].get(name, {})
            states = {}
            for t, _, state, n in journals.get(name, {}).get("counts", []):
                if t == ids["straight"]:
                    states[state] = states.get(state, 0) + n
            w(f"| {name} | {r.get('interrupt', {}).get('state', '-')} | {r.get('run', {}).get('state', '-')} "
              f"{r.get('run', {}).get('seconds', '-')} | {s.get('run', {}).get('state', '-')} "
              f"{s.get('run', {}).get('seconds', '-')} | " +
              " | ".join(str(states.get(k, 0)) for k in ("written", "excluded", "failed", "blocked", "pending")) + " |")
        agree = []
        for name, journal in journals.items():
            by = {}
            for t, mapping, state, n in journal["counts"]:
                by.setdefault(t, {})[(mapping, state)] = n
            if by.get(ids["resumed"]) != by.get(ids["straight"]):
                agree.append(name)
        w(f"\nOutcomes alike on both targets: {'yes' if not agree else 'no, ' + ', '.join(agree)}.")
        if missed:
            w("\n**Not interrupted**, though a source table has more than a page: " +
              ", ".join(f"{m['set']} ({m['rows']} rows, {m['interrupt']})" for m in missed) + ".")
        w("")
        review = [(name, mapping, state, reason, n) for name, journal in journals.items()
                  for t, mapping, state, reason, n in journal["reasons"] if t == ids["straight"]]
        if review:
            w("### For review (straight target)\n")
            w("| Set | Mapping | State | Reason | Rows |\n|---|---|---|---|---:|")
            for name, mapping, state, reason, n in review[:200]:
                w(f"| {name} | {mapping} | {state} | {reason.replace('|', '/')[:160]} | {n} |")
            if len(review) > 200:
                w(f"\n{len(review) - 200} more in result.json.")
            w("")
        if self.failures:
            w("### Runs that failed\n")
            for failure in self.failures:
                w(f"- {failure}")
            w("")
        w("## The two targets\n")
        w("The second target starts as a copy of the first's seeded database; every column is compared, stamps too, but "
          "a blob's storage key and the time the store took it, a payment's version stamp (a later pass advances it), "
          "and the operator's account; a sealed field counts by "
          "whether it holds a value (its ciphertext is random on each target), and a runtime entity's table is left "
          "out.\n")
        w(f"{len(comparison['changed'])} tables changed by the import; "
          f"{'all alike on both targets' if not comparison['differs'] else 'differing: ' + ', '.join(comparison['differs'])}.")
        for name, tables in changed_by_seed.items():
            w(f"Seed reload on {name} changed {len(tables)} tables, without their stamps"
              f"{': ' + ', '.join(tables[:30]) if tables else ''}.")
        w("\n## Reconciliation\n")
        w("Source, target after its seed load, and after the import (straight target); for review where they "
          "differ.\n")
        w("| Projection | Source | Seeded | Imported |\n|---|---|---|---|")
        for label, _ in self.RECONCILE + self.SOURCE_BOOKS:
            cells = [json.dumps(x.get(label), default=str)[:400].replace("|", "/")
                     for x in (source, seeded, reconciled["straight"])]
            w(f"| {label} | " + " | ".join(cells) + " |")
        missing = {}
        for kind in ("members", "permissions"):
            src_counts = source.get(kind) or {}
            got = reconciled["straight"].get(kind) or {}
            if isinstance(src_counts, dict) and "error" not in src_counts and isinstance(got, dict):
                short = {g: [n, got.get(g, 0)] for g, n in src_counts.items() if got.get(g, 0) < n}
                if short:
                    missing[kind] = short
        w(f"\nAccess: {'every active source grant has a target row' if not missing else 'fewer active target rows than the source: ' + json.dumps(missing)}.\n")
        w("## Extensions\n")
        w(f"The source's columns against the stock Java schema: {extensions.get('compared')}.")
        for key, what in [("site_tables", "Tables of the site's own"), ("extra_columns", "Columns the site added"),
                          ("missing_columns", "Stock columns the source lacks (another Java version)")]:
            if extensions.get(key):
                w(f"\n{what}: " + json.dumps(extensions[key])[:3000])
        w("\n## Source dispositions\n")
        summary = {}
        for row in disposition:
            key = row["disposition"]
            summary.setdefault(key, [0, 0])
            summary[key][0] += 1
            summary[key][1] += row["rows"]
        w("| Disposition | Tables | Rows |\n|---|---:|---:|")
        for key, (n, rows) in sorted(summary.items()):
            w(f"| {key} | {n} | {rows:,} |")
        w("\nEvery table with rows (the rest are empty). For each set that reads a table: the outcomes of its route, the "
          "mapping that says where the rows went, and the rows it leaves unaccounted for. A table two sets read is "
          "covered by the one that takes it whole.\n")
        w("| Table | Rows | Disposition | Reason | Sets: route outcomes (unaccounted) | Covered by |")
        w("|---|---:|---|---|---|---|")
        for row in disposition:
            if not row["rows"]:
                continue
            parts = []
            for set_name, entry in row["sets"].items():
                route = ", ".join(f"{k} {v}" for k, v in sorted(entry["route"].items())) or "no route"
                left = "" if entry["unaccounted"] is None else f" ({entry['unaccounted']})"
                parts.append(f"{set_name}: {route}{left}")
            w(f"| {row['table']} | {row['rows']:,} | {row['disposition']} | {row['reason']} | "
              f"{'; '.join(parts) or '-'} | {row['covered_by'] or '-'} |")
        (self.work / "report.md").write_text("\n".join(out) + "\n")


if __name__ == "__main__":
    os.umask(0o077)
    sys.exit(Rehearsal(parse_args()).main())
