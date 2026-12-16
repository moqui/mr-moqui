"""F2/F3 rehearsal with a saved writer, a disposable embedded cluster and a restore.

Two modes. With --old alone, the older writer is the Step 1 baseline build (baseline/revisions.txt). With --old-ref,
it is a prior release's binary and the ref of its source (its tag, v<version> by default for ./moq old-writers): the
database starts as that release makes it, the new binary upgrades it, the older one writes again, and it loads its own
seed data once more into the upgraded tables (an older member's writes beside the new release, plans/Data-Model-Review.md
§2 and §9 step 9)."""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from baseline.workloads.measure import execute, report

ROOT = Path.cwd()
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--old", type=Path, required=True)
parser.add_argument("--new", type=Path, required=True)
parser.add_argument("--old-ref", help="the git ref of the older binary's source: a prior release's tag")
parser.add_argument("--apps", help="with --old-ref, the add-on components to run beside the framework, comma separated, "
                                   "or none (default: each of runtime/components/addon, each of which must have the ref)")
args = parser.parse_args()
sys.path.insert(0, str(Path(__file__).resolve().parent / "import"))
import binary as build  # noqa: E402

build.check(args.new, ROOT)
base = ROOT / "target/data-model"
base.mkdir(parents=True, exist_ok=True)
runtime = Path(tempfile.mkdtemp(dir=base, prefix="older-writer-"))
print(runtime, flush=True)
env = {k: v for k, v in os.environ.items() if not k.lower().startswith("moqui_")}
env.update(MOQUI_RUNTIME=str(runtime), MOQUI_SHARED_RUNTIME="off")
version = subprocess.run([args.old, "version"], capture_output=True, text=True, check=True).stdout.strip()
if args.old_ref:
    # A prior release: its binary's version must be the ref's, and the ref must be there to take its runtime from.
    original = subprocess.run(["git", "rev-parse", "--verify", args.old_ref + "^{commit}"], capture_output=True,
                              text=True, check=True).stdout.strip()
    tagged = args.old_ref.removeprefix("v")
    if not version.startswith(f"moqui {tagged} ") and not version.startswith(f"moqui {tagged}("):
        print(f"--old is {version.split(':')[0]}, not the release of {args.old_ref}", flush=True)
else:
    pins = Path(__file__).with_name("baseline").joinpath("revisions.txt").read_text().splitlines()
    original = next(line.split()[0] for line in pins if line.endswith("  ."))
    # The older writer is the baseline build: the same version and features. The capture machine's binary has the
    # recorded digest; one built elsewhere from the pinned revision differs in digest and writes the same, so it is
    # named, not refused.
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
if (ROOT / libs).is_dir():
    shutil.copytree(ROOT / libs, runtime / libs, dirs_exist_ok=True)
components = runtime / "components"
components.mkdir()
shutil.copytree(runtime / "runtime/conf", runtime / "conf")
shutil.copy(runtime / "runtime/components/components.xml", components)
# The applications (F2 names them): each add-on at the ref of the older release, beside the framework, in its own
# repository; the new side is the checkout's.
apps = []
if args.old_ref and args.apps != "none":
    names = ([a.strip() for a in args.apps.split(",") if a.strip()] if args.apps else
             sorted(d.name for d in (ROOT / "runtime/components/addon").iterdir() if (d / "component.xml").is_file()))
    for name in names:
        repo = ROOT / "runtime/components/addon" / name
        found = subprocess.run(["git", "-C", repo, "rev-parse", "--verify", "-q", args.old_ref + "^{commit}"],
                               capture_output=True, text=True)
        if found.returncode:
            raise SystemExit(f"{name} has no {args.old_ref} (git fetch --tags there), or leave it out with --apps")
        old = runtime / "old-apps" / name
        old.mkdir(parents=True)
        subprocess.run(["git", "-C", repo, "archive", "--output", old.parent / f"{name}.tar", found.stdout.strip()],
                       check=True)
        subprocess.run(["tar", "-xf", old.parent / f"{name}.tar", "-C", old], check=True)
        apps.append(name)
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


def use(new):
    """The new release's components, or the older one's."""
    link = components / "base"
    link.unlink(missing_ok=True)
    link.symlink_to((ROOT if new else runtime) / "runtime/components/base")
    for name in apps:
        link = components / "addon" / name
        link.unlink(missing_ok=True)
        link.symlink_to(ROOT / "runtime/components/addon" / name if new else runtime / "old-apps" / name)


def write(label, new, rows):
    use(new)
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
if args.old_ref:
    # The new release loads its own seed, framework and applications, as an upgrade does; then the older release loads
    # its seed again into the tables the new one upgraded and wrote: a new required column, a changed key or type, or a
    # new unique index on what it writes fails here.
    seed = "types=seed,seed-initial,install"
    use(True)
    call(args.new, "new-seed", "load", seed)
    use(False)
    call(args.old, "old-seed", "load", seed)
    print(f"The older release ({args.old_ref}, with {', '.join(apps) or 'no applications'}) loaded its seed data "
          "into the database the new one upgraded and seeded", flush=True)
print("Older insert and update, nullable addition, deprecated field and table, backup and restore OK")
