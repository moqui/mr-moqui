"""F2/F3 rehearsal with a saved writer, a disposable embedded cluster and a restore."""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from baseline.workloads.measure import execute, report

ROOT = Path.cwd()
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--old", type=Path, required=True)
parser.add_argument("--new", type=Path, required=True)
args = parser.parse_args()
base = ROOT / "target/data-model"
base.mkdir(parents=True, exist_ok=True)
runtime = Path(tempfile.mkdtemp(dir=base, prefix="older-writer-"))
print(runtime, flush=True)
env = {k: v for k, v in os.environ.items() if not k.lower().startswith("moqui_")}
env.update(MOQUI_RUNTIME=str(runtime), MOQUI_SHARED_RUNTIME="off")
pins = Path(__file__).with_name("baseline").joinpath("revisions.txt").read_text().splitlines()
original = next(line.split()[0] for line in pins if line.endswith("  ."))
# The older writer is the baseline build: the same version and features. The capture machine's binary has the recorded
# digest; one built elsewhere from the pinned revision differs in digest and writes the same, so it is named, not refused.
version = subprocess.run([args.old, "version"], capture_output=True, text=True, check=True).stdout.strip()
if version != pins[0]:
    raise ValueError("Use a build of the pinned revision for --old: " + version)
digest = hashlib.sha256()
with args.old.open("rb") as binary:
    for chunk in iter(lambda: binary.read(1 << 20), b""):
        digest.update(chunk)
if digest.hexdigest() != pins[1].split()[0]:
    print(f"--old is not the captured binary; it must be built from {original}", flush=True)
subprocess.run(["git", "archive", "--output", runtime / "base.tar", original,
                "runtime/components/base", "runtime/conf", "runtime/components/components.xml"], check=True)
subprocess.run(["tar", "-xf", "base.tar"], cwd=runtime, check=True)
libs = Path("runtime/components/base/webroot/screen/webroot/libs")
shutil.copytree(ROOT / libs, runtime / libs, dirs_exist_ok=True)
components = runtime / "components"
components.mkdir()
shutil.copytree(runtime / "runtime/conf", runtime / "conf")
shutil.copy(runtime / "runtime/components/components.xml", components)
fixture = components / "addon/compatibility"
(fixture / "entity").mkdir(parents=True)
(fixture / "component.xml").write_text('<component name="compatibility" version="1"/>')
cluster = runtime / "db/embedded"
dump = runtime / "moqui.dump"


def call(binary, label, *args):
    log = runtime / (label + ".log")
    with log.open("w") as stream:
        result = subprocess.run([binary, *args], env=env, stdout=stream, stderr=subprocess.STDOUT)
    if result.returncode or " ERROR " in log.read_text():
        raise RuntimeError(f"Inspect {log}")


def write(label, new, rows):
    link = components / "base"
    link.unlink(missing_ok=True)
    link.symlink_to((ROOT if new else runtime) / "runtime/components/base")
    mark = ' deprecated="true"' if new else ''
    added = '<field name="newValue" type="text-medium"/>' if new else ''
    (fixture / "entity/Probe.xml").write_text(f"""<entities>
    <entity entity-name="Probe" package="compat">
        <field name="probeId" type="id" is-pk="true"/>
        <field name="legacyValue" type="text-medium"{mark}/>{added}
    </entity>
    <entity entity-name="Retired" package="compat"{mark}>
        <field name="retiredId" type="id" is-pk="true"/>
    </entity>
</entities>""")
    data = runtime / f"{label}.xml"
    data.write_text(f'<entity-facade-xml type="seed">{rows}</entity-facade-xml>')
    call(args.new if new else args.old, label, "load", f"location={data}")


def verify():
    rows = execute(runtime, [report("SELECT jsonb_agg(jsonb_build_array(probe_id,legacy_value,new_value) "
                                    "ORDER BY probe_id) FROM probe"),
                             report("SELECT jsonb_agg(retired_id ORDER BY retired_id) FROM retired")])
    if rows != [[["one", "edited", "keep"], ["two", "inserted", None]], ["after", "before"]]:
        raise ValueError(f"Unexpected state {rows}")


write("original", False, '<compat.Probe probeId="one" legacyValue="initial"/><compat.Retired retiredId="before"/>')
write("upgrade", True, '<compat.Probe probeId="one" newValue="keep"/>')
write("replay", False, '<compat.Probe probeId="one" legacyValue="edited"/>'
      '<compat.Probe probeId="two" legacyValue="inserted"/><compat.Retired retiredId="after"/>')
verify()
call(args.new, "backup", "save-db", cluster, dump)
execute(runtime, ["DELETE FROM probe", "DELETE FROM retired"])
if execute(runtime, [report("SELECT (SELECT count(*) FROM probe) + (SELECT count(*) FROM retired)")]) != [0]:
    raise ValueError("Rows remain before restore")
call(args.new, "restore", "load-save", cluster, dump)
verify()
print("Older insert and update, nullable addition, deprecated field and table, backup and restore OK")
