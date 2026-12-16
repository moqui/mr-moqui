"""Capture the linked models with the baseline binary. Run from the MR checkout."""
import argparse
import hashlib
import json
import os
import re
from pathlib import Path
import shutil
import subprocess
import tempfile
from xml.etree import ElementTree as ET

HERE = Path(__file__).resolve().parent
COMPONENTS = Path.cwd() / "runtime/components"
FRAMEWORK = COMPONENTS / "base/framework"
DEFAULT = Path("conf/MoquiDefaultConf.xml")
SETS = {"framework": ("base", "dev"), "apps": ("base", "addon", "dev", "test")}


def mr_runtime(runtime, kind):
    components = runtime / "components"
    components.mkdir(parents=True)
    shutil.copytree(COMPONENTS.parent / "conf", runtime / "conf")
    shutil.copy(COMPONENTS / "components.xml", components)
    for name in SETS[kind]:
        group = COMPONENTS / name
        (components / name).symlink_to(group)
        for marker in group.glob("*/component.xml"):
            if ET.parse(marker).getroot().get("disabled") != "true":
                yield marker.parent


def read_conf(path):
    # Some MR conf comments include command flags with double dashes.
    return ET.ElementTree(ET.fromstring(re.sub(r"<!--.*?-->", "", path.read_text(), flags=re.S)))


def java_project(work, java):
    # --java uses MR's dictionary and boot configuration. Java's legacy conf contains
    # default-property settings that MR rejects. Mount just the component graph and entities.
    project = work / "project"
    project.mkdir()
    (project / "framework").symlink_to(java / "framework")
    for directory in sorted((java / "runtime").glob("*component")):
        group = directory.name
        for source in (java / "runtime" / group).iterdir():
            if not source.is_dir():
                continue
            target = project / "runtime" / group / source.name
            target.mkdir(parents=True)
            for name in ("component.xml", "entity"):
                if (source / name).exists():
                    (target / name).symlink_to(source / name)

    # Discover Java XML from the mounted directories. Don't also load MR-only files.
    boot = work / "boot"
    (boot / "conf").mkdir(parents=True)
    shutil.copy(FRAMEWORK / "component.xml", boot)
    conf = read_conf(FRAMEWORK / DEFAULT)
    for parent in conf.iter():
        for node in list(parent):
            if node.tag in ("load-entity", "service-file"):
                parent.remove(node)
    conf.write(boot / DEFAULT, encoding="utf-8")
    return project, boot


def dialects(conf):
    databases = read_conf(conf).find("database-list")
    types = {d.attrib["type"]: d.attrib["default-sql-type"] for d in databases.findall("dictionary-type")}
    result = {}
    for name in ("postgres", "mysql8", "mysql"):
        db = databases.find(f"database[@name='{name}']")
        overrides = {d.attrib["type"]: d.attrib["sql-type"] for d in db.findall("database-type")}
        result[name] = {"sqlTypes": {**types, **overrides}, "database": db.attrib,
                        "columnReplacements": [n.attrib for n in db.findall("name-replace")]}
    return result


def sources(components):
    # The facade tolerates a missing or broken file. Independently check its coverage.
    names = set()
    files = {}
    for component in components:
        for path in (component / "entity").rglob("*.xml"):
            root = ET.parse(path).getroot()
            if root.tag != "entities":
                continue
            key = f"{component.name}/{path.relative_to(component)}"
            files[key] = hashlib.sha256(path.read_bytes()).hexdigest()
            for node in root:
                if node.tag in ("entity", "view-entity"):
                    names.add(node.attrib["package"] + "." + node.attrib["entity-name"])
    return names, files


def definition(path):
    doc = json.loads(path.read_text())
    model = doc.pop("entity")
    model["attributes"] = doc["attributes"]
    model["component"] = doc["component"]
    model["location"] = doc["location"]
    model["pkFields"] = model["pkFields"].split(", ") if model["pkFields"] else []
    model["allFieldNames"] = doc["names"]
    for index in model["indexes"]:
        index["fields"] = index["fields"].split(", ")
        if not set(index["fields"]).issubset(doc["names"]):
            raise ValueError(f"Unknown field in {path} {index['name']}")
    if not model["isView"]:
        keys = [f["name"] for f in model["fields"] if f["pk"]]
        if not keys or keys != model["pkFields"] or [f["name"] for f in model["fields"]] != doc["names"]:
            raise ValueError(f"Inconsistent fields for {path}")
    for field, info in zip(model["fields"], doc["fields"], strict=True):
        if info["name"] != field["name"] or not info["columnName"]:
            raise ValueError(f"Missing column for {path} {field['name']}")
        for key in ("columnName", "enableAuditLog", "enableLocalization", "aiOptOut"):
            field[key] = info[key]
        field.pop("description")
    for rel in model["relationships"]:
        for key in ("description", "relatedTitle", "relatedHref"):
            rel.pop(key)
    for member in model["members"]:
        member.pop("href")
    model.pop("ecaRules")
    model["extensions"].sort(key=lambda ext: (ext["location"], ext["line"]))
    return model


def export(binary, java, work, kind):
    templates = work / "templates"
    templates.mkdir()
    shutil.copy(HERE / "Entity.fancy", templates)
    (templates / "Index.fancy").write_text('${JSON.stringify(ec.entity.getAllEntityNames())}\n')
    for name in ("EntityPackage", "TypeIndex"):
        (templates / f"{name}.fancy").write_text("index\n")

    docs = work / "docs"
    command = [binary, "autodoc", "--kinds", "entity", "--templates", templates, "--out", docs]
    env = {k: v for k, v in os.environ.items() if not k.lower().startswith("moqui_")}
    env["MOQUI_SHARED_RUNTIME"] = "off"
    if kind == "java":
        project, boot = java_project(work, java)
        command.extend(["--java", project])
        env["MOQUI_FRAMEWORK"] = str(boot)
        components = [project / "framework", *(project / "runtime").glob("*/*")]
        conf = java / "framework/src/main/resources/MoquiDefaultConf.xml"
    else:
        components = list(mr_runtime(work / "runtime", kind))
        env["MOQUI_RUNTIME"] = str(work / "runtime")
        conf = FRAMEWORK / DEFAULT
    names, files = sources(components)
    run = subprocess.run(command, env=env, capture_output=True, text=True)
    if run.returncode or " ERROR " in run.stdout + run.stderr:
        raise RuntimeError(run.stdout + run.stderr)
    loaded = set(json.loads((docs / "README.md").read_text()))
    entities = {}
    for path in (docs / "entity").rglob("*.md"):
        if path.name != "README.md":
            model = definition(path)
            name = model["fullName"]
            if name in entities:
                raise ValueError(f"Duplicate definition for {name}")
            entities[name] = model
    if not names or loaded != names or entities.keys() != loaded:
        raise ValueError(f"{kind} source/facade difference {names ^ loaded}, "
                         f"facade/export difference {loaded ^ entities.keys()}")
    unresolved = {r["related"] for entity in entities.values() for r in entity["relationships"]} - loaded
    if unresolved:
        raise ValueError(f"{kind} unresolved relationship targets {unresolved}")
    mappings = dialects(conf)
    field_types = {field["type"] for model in entities.values() for field in model["fields"]}
    for dialect, mapping in mappings.items():
        missing = field_types - mapping["sqlTypes"].keys()
        if missing:
            raise ValueError(f"{kind} {dialect} missing SQL mappings for {missing}")
    return {"dialects": mappings, "entities": entities, "sourceFiles": files}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path("target/release/moqui"))
    parser.add_argument("--java", type=Path, default=Path("../moqui"))
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    for kind in (*SETS, "java"):
        with tempfile.TemporaryDirectory(dir=args.out) as directory:
            data = export(args.binary.resolve(), args.java.resolve(), Path(directory).resolve(), kind)
        path = args.out / (kind + ".json")
        path.write_text(json.dumps(data, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        print(hashlib.sha256(path.read_bytes()).hexdigest(), "", path.name)
