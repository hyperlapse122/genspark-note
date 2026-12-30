#!/usr/bin/env python3
"""Validate the pinned migration ledger without running the mapped tests."""

import argparse
import csv
import hashlib
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parent.parent
BASE = "157dbeb2a4fee9061fce2f347f4918d91aa6148b"
FIELDS = ["baseline_path", "mode", "git_blob", "disposition", "destination", "reason"]
STATUSES = {"moved", "rewritten", "consolidated", "excluded"}


def fail(message):
    raise ValueError(message)


def check(path, baseline_repo):
    with path.open(newline="", encoding="utf-8") as source:
        reader = csv.DictReader(source, delimiter="\t")
        if reader.fieldnames != FIELDS:
            fail("invalid header")
        rows = list(reader)
    if len(rows) != 160:
        fail(f"expected 160 rows, found {len(rows)}")
    records = {}
    for row in rows:
        original = row["baseline_path"]
        if not original or original in records:
            fail(f"missing or duplicate baseline path: {original}")
        if row["mode"] not in {"100644", "100755", "120000"}:
            fail(f"invalid mode for {original}")
        if not re.fullmatch(r"[0-9a-f]{40}", row["git_blob"]):
            fail(f"invalid blob for {original}")
        if row["disposition"] not in STATUSES or not row["reason"].strip():
            fail(f"invalid disposition or reason for {original}")
        if row["disposition"] == "excluded":
            if row["destination"] != "-":
                fail(f"excluded path has a destination: {original}")
        else:
            for destination in row["destination"].split(";"):
                relative = Path(destination)
                if relative.is_absolute() or ".." in relative.parts or not (ROOT / relative).is_file():
                    fail(f"missing or invalid destination {destination!r} for {original}")
                if row["disposition"] == "moved":
                    data = (ROOT / relative).read_bytes()
                    object_bytes = f"blob {len(data)}\0".encode() + data
                    if hashlib.sha1(object_bytes).hexdigest() != row["git_blob"]:
                        fail(f"moved file changed: {original}")
        records[original] = (row["mode"], row["git_blob"])

    print(f"Checked {len(rows)} ledger rows and their current destinations.")
    if baseline_repo is None:
        return
    result = subprocess.run(
        ["git", "--no-replace-objects", "ls-tree", "-r", "--full-tree", BASE], cwd=baseline_repo,
        text=True, capture_output=True, check=False,
    )
    if result.returncode != 0:
        fail(f"could not read the pinned Git tree in {baseline_repo}. {result.stderr.strip()}")
    baseline = {}
    for line in result.stdout.splitlines():
        meta, name = line.split("\t", 1)
        mode, kind, blob = meta.split()
        if kind != "blob":
            fail(f"unexpected baseline object for {name}: {kind}")
        baseline[name] = (mode, blob)
    if records != baseline:
        missing = sorted(baseline.keys() - records.keys())
        extra = sorted(records.keys() - baseline.keys())
        changed = sorted(k for k in baseline.keys() & records.keys() if baseline[k] != records[k])
        fail(f"baseline mismatch. Missing {missing}, extra {extra}, metadata mismatch {changed}")
    print(f"Git tree matched {BASE}.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("inventory", nargs="?", type=Path, default=ROOT / "docs/migration/files.tsv")
    parser.add_argument(
        "--baseline", type=Path, metavar="REPO", nargs="?", const=ROOT,
        help="also compare with the pinned Git tree in REPO, or in this checkout when omitted",
    )
    args = parser.parse_args()
    try:
        check(args.inventory, args.baseline)
    except (OSError, ValueError, csv.Error) as error:
        print(f"migration inventory: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
