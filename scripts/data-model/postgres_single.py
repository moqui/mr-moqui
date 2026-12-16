"""Statements on a disposable runtime's embedded PostgreSQL in single-user mode, for the import fixtures and the older
writers' check (compatibility.py): execute runs them and answers each row a report statement raised."""
import json
import re
import subprocess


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


def report(sql):
    return f"DO $body$ BEGIN RAISE LOG 'DATA %', ({sql}); END $body$"
