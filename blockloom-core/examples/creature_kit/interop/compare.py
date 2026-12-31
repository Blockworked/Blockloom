#!/usr/bin/env python3
"""Read three source trees and find common edits. Never update a ref or a checkout."""
import argparse
from difflib import SequenceMatcher
import subprocess as sp
from pathlib import Path

BASE = "30e533cab6dd0d7c0aa77de5900981b50cc59774"
LIFE = "21e74c0489ae349b865fbc575c2499c6dfd17c34"
KIT_BASE = "9717fa24"


def git(where, *args):
    return sp.check_output(["git", "-C", where, *args]).decode().splitlines()


def edits(old, current):
    return [(i, j) for op, i, j, x, y in SequenceMatcher(
        None, old, current, autojunk=False).get_opcodes() if op != "equal"]


def compare(base, left, right):
    a, b = edits(base, left), edits(base, right)
    return [(i, j, k, l) for i, j in a for k, l in b if max(i, k) <= min(j, l)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("life_repo", type=Path)
    parser.add_argument("--kit-repo", type=Path, default=Path.cwd())
    parser.add_argument("--kit", default="HEAD")
    parser.add_argument("--life", default=LIFE)
    parser.add_argument("--life-base", default=BASE,
                        help="Master included in the 515 revision, for separating unrelated changes")
    args = parser.parse_args()
    kit = args.kit_repo
    life = args.life_repo
    living = set(git(life, "diff", "--name-only", args.life_base, args.life))
    upstream = set(git(life, "diff", "--name-only", BASE, args.life_base))
    feature = set(git(kit, "diff", "--name-only", KIT_BASE, args.kit))
    other = set(git(kit, "diff", "--name-only", BASE, KIT_BASE))
    print(len(living), "changed in 515,", len(feature), "in the kit")
    print("Other shared paths on the kit baseline", sorted(living & other))
    print("Ranges are common-base line boundaries. A pair of equal numbers means insertion.")
    for path in sorted((living | upstream) & feature):
        base = git(kit, "show", f"{BASE}:{path}")
        left = git(life, "show", f"{args.life}:{path}")
        right = git(kit, "show", f"{args.kit}:{path}")
        if path in upstream:
            prior = git(life, "show", f"{args.life_base}:{path}")
            print("included master", path, compare(base, prior, right) or "disjoint")
        if path in living:
            print("515", path, compare(base, left, right) or "disjoint")


if __name__ == "__main__":
    main()
