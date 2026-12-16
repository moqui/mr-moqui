"""Check shipped grant IDs and optionally export normalized legacy keys as JSON Lines.

Run from the framework root with all application components installed:
    python3 plans/archive/data-model-review/grant_seeds.py [--inventory target/grant-periods.jsonl]

IDs are literals in data files, never assigned by the loader from these keys. Keep a period's ID
when correcting dates. A return after a gap gets a new ID. A later override keeps the earlier ID.
"""

import argparse
from collections import Counter
from datetime import datetime, timezone
import json
from pathlib import Path
from xml.etree import ElementTree


def start_millis(value):
    if value.lstrip("-").isdecimal():
        return int(value)
    stamp = datetime.fromisoformat(value)
    if stamp.tzinfo is None:
        stamp = stamp.replace(tzinfo=timezone.utc)
    if stamp.microsecond % 1000:
        raise ValueError(f"sub-millisecond seed start needs a more precise inventory: {value}")
    return (stamp - datetime(1970, 1, 1, tzinfo=timezone.utc)) // datetime.resolution // 1000


def periods(node, parent=None):
    """Use relationship names only in their declaring entity. CapabilityBundle.permissions is not a grant."""
    name = node.tag.rsplit(".", 1)[-1]
    container = parent.tag.rsplit(".", 1)[-1] if parent is not None else ""
    if name == "UserGroupMember" or (name == "groups" and container in ("UserAccount", "userAccounts")):
        yield "Member", "userId", node, parent
    elif name in ("UserGroupPermission", "userGroupPermissions") or (
        name == "permissions" and container in ("UserGroup", "userGroups", "UserGroupMember")
    ):
        yield "Permission", "userPermissionId", node, parent
    for child in node:
        yield from periods(child, node)


def inventory(components):
    for component in sorted(components.glob("*/*")):
        if component.name == "template" or not (component / "component.xml").is_file():
            continue
        for directory in ("data", "entity", "test/data"):
            for path in sorted((component / directory).rglob("*.xml")):
                root = ElementTree.parse(path).getroot()
                roots = root.iter("seed-data") if directory == "entity" else [root]
                for block in roots:
                    for kind, field, node, parent in periods(block):
                        key = "userGroup" + kind + "Id"
                        prefix = ("TEST" if directory == "test/data" else "SEED") + "_UG" + kind[0] + "_"
                        period_id = node.get(key, "")
                        if not period_id.startswith(prefix) or len(period_id) > 40:
                            raise ValueError(f"{path}: missing or invalid {key} in {node.attrib}")
                        owner = parent.attrib if parent is not None else {}
                        group = node.get("userGroupId", owner.get("userGroupId"))
                        subject = node.get(field, owner.get(field))
                        if not group or not subject or not node.get("fromDate"):
                            raise ValueError(f"{path}: incomplete legacy key for {period_id}")
                        yield {
                            "id": period_id,
                            "entity": "UserGroup" + kind,
                            "legacy": [group, subject, start_millis(node.get("fromDate"))],
                            "thruDate": node.get("thruDate"),
                            "file": str(path.relative_to(components)),
                            "tag": node.tag,
                            "fixture": directory == "test/data",
                        }


def check(rows):
    keys, ids = {}, {}
    files = set()
    counts = Counter()
    for row in rows:
        key = (row["entity"], *row["legacy"])
        period = row["id"]
        if ids.setdefault(period, key) != key or keys.setdefault(key, period) != period:
            raise ValueError(f"{row['file']}: conflicting period identity {period} for {key}")
        if not row["fixture"]:
            files.add(row["file"])
            counts[row["tag"]] += 1
    print(f"{sum(counts.values())} shipped declarations in {len(files)} files")
    for tag, count in sorted(counts.items()):
        print(f"{tag}: {count}")
    print(f"{sum(k.startswith('SEED_') for k in ids)} shipped periods, {sum(k.startswith('TEST_') for k in ids)} fixtures")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--inventory", type=Path)
    args = parser.parse_args()
    rows = list(inventory(Path("runtime/components")))
    check(rows)
    if args.inventory:
        with args.inventory.open("w", encoding="utf-8") as stream:
            for row in rows:
                print(json.dumps(row), file=stream)
