"""Check saved Step 1 inputs, including known differences. Run against the pinned model only."""
import argparse
import hashlib
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent


def verify_files(directory, manifest):
    for line in manifest.read_text().splitlines():
        digest, name = line.split()
        path = directory / name
        if hashlib.sha256(path.read_bytes()).hexdigest() != digest:
            raise ValueError(f"Unexpected digest for {path}")


def verify_keys(data, kind, dialect, db, entities):
    pg = dialect == "postgres"
    path = data / f"{kind}-{dialect}-{db}.tsv"
    keys = {}
    columns = {}
    for line in path.read_text().splitlines():
        row = line.split("\t")
        if len(row) != (8 if pg else 9):
            raise ValueError(f"Malformed row in {path}: {line}")
        if pg and row[1] != "public":
            continue
        table = row[2 if pg else 1].upper()
        if row[0] == "column":
            columns.setdefault(table, set()).add(row[4 if pg else 3].upper())
        elif row[0] == "constraint":
            if pg and row[4].startswith("PRIMARY KEY ("):
                keys[table] = dict(enumerate(row[4][13:-1].replace('"', '').upper().split(", ")))
            if not pg and row[2] == "PRIMARY":
                keys.setdefault(table, {})[int(row[3])] = row[4]
    replacements = {r["original"]: r["replace"] for r in entities["dialects"][dialect]["columnReplacements"]}
    expected = {}
    for entity in entities["entities"].values():
        if entity["isView"] or entity["group"] == "logging":
            continue
        if (entity["group"] == "content") != (db == "moqui_content"):
            continue
        expected[entity["table"]] = entity
    # Before the cleanup both MySQL dialects fail this table's DDL.
    if not pg and db == "moqui":
        del expected["LOCALIZED_ENTITY_FIELD"]
    if expected.keys() != columns.keys():
        raise ValueError(f"{path}: table differences {expected.keys() ^ columns.keys()}")
    for table, entity in expected.items():
        fields = {f["name"]: replacements.get(f["columnName"], f["columnName"]) for f in entity["fields"]}
        missing = set(fields.values()) - columns[table]
        if missing:
            raise ValueError(f"{path}: {table} missing {missing}")
        actual = [v for k, v in sorted(keys.get(table, {}).items())]
        wanted = [fields[f] for f in entity["pkFields"]]
        if actual != wanted:
            raise ValueError(f"{path}: {table} primary key {actual} vs {wanted}")
    print(path.name, len(expected), "tables and keys OK")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("models", type=Path)
    parser.add_argument("catalogs", type=Path)
    args = parser.parse_args()
    verify_files(args.models, HERE / "model/SHA256SUMS")
    verify_files(args.catalogs, HERE / "catalog.sha256")
    for kind in ("framework", "apps"):
        entities = json.loads((args.models / f"{kind}.json").read_text())
        for dialect in ("postgres", "mysql8", "mysql"):
            for db in ("moqui", "moqui_content"):
                verify_keys(args.catalogs, kind, dialect, db, entities)
