#!/usr/bin/env python3
"""Merge and validate the per-platform catalogs before publishing a release."""

import hashlib
import json
from pathlib import Path
import sys
import zipfile

import hub_download


def verify_players(players, index):
    expected = sorted(
        f"{target}/{flavor}/libblockloom_runtime.so"
        for target in ("aarch64-linux-android", "x86_64-linux-android")
        for flavor in ("offline", "multiplayer")
    )
    hub_download.verify_file(players, index["sha256"], index["size"])
    with zipfile.ZipFile(players) as archive:
        if sorted(index["players"]) != expected or sorted(archive.namelist()) != expected:
            raise ValueError("Incomplete Android players: rebuild the release archive")
        for name in expected:
            with archive.open(name) as library:
                if hashlib.file_digest(library, "sha256").hexdigest() != index["players"][name]:
                    raise ValueError(f"Wrong checksum for {name}: rebuild the player index")


def combine(directory):
    entries = []
    catalogs = sorted(directory.glob("catalog-*.json"))
    if len(catalogs) != 3:
        raise ValueError("Expected one catalog for each desktop platform")
    for path in catalogs:
        entries.extend(json.loads(path.read_bytes())["releases"])
    result = {"schema": 1, "releases": entries}
    hub_download.catalog_data(result, "")
    if len({entry["version"] for entry in entries}) != 1 or len(entries) != 3:
        raise ValueError("All platform packages must share one release version")
    android = None
    for entry in entries:
        editor = directory / entry["asset"]
        hub_download.verify_file(editor, entry["sha256"], entry["size"])
        with zipfile.ZipFile(editor) as archive:
            index = json.loads(archive.read("players/android-players.json"))
        if index["version"] != entry["version"] or (android is not None and android != index):
            raise ValueError("Android players differ: package the same release index in every editor")
        android = index
    players = directory / f"blockloom-android-players-{android['version']}.zip"
    verify_players(players, android)
    (directory / "blockloom-catalog.json").write_text(json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    combine(Path(sys.argv[1]))
