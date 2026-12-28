#!/usr/bin/env python3
"""Merge and validate the per-platform catalogs before publishing a release."""

import hashlib
import json
from pathlib import Path
import sys
import zipfile

import hub_download


# Every desktop, then the engines each computer can link for another one.
DESKTOPS = {"x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "aarch64-apple-darwin"}
ENGINES = {(target, host) for host in DESKTOPS for target in DESKTOPS - {host, "aarch64-apple-darwin"}}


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
    entries, platforms = [], []
    for path in sorted(directory.glob("catalog-*.json")):
        catalog = json.loads(path.read_bytes())
        entries.extend(catalog["releases"])
        platforms.extend(catalog.get("platforms", []))
    result = {"schema": 1, "releases": entries, "platforms": platforms}
    hub_download.catalog_data(result, "")
    if {entry["target"] for entry in entries} != DESKTOPS:
        raise ValueError("Expected one package for each desktop platform")
    found = {(entry["target"], entry.get("host")) for entry in platforms}
    missing = ({(target, None) for target in DESKTOPS} | ENGINES) - found
    if missing:
        names = ", ".join(sorted(f"{target} on {host}" if host else target for target, host in missing))
        raise ValueError(f"Missing export platforms: {names}")
    if len({entry["version"] for entry in entries + platforms}) != 1:
        raise ValueError("All platform packages must share one release version")
    android = None
    for entry in entries:
        with hub_download.editor_archive(directory, entry) as editor, zipfile.ZipFile(editor) as archive:
            index = json.loads(archive.read("players/android-players.json"))
        if index["version"] != entry["version"] or (android is not None and android != index):
            raise ValueError("Android players differ: package the same release index in every editor")
        android = index
    players = directory / f"blockloom-android-players-{android['version']}.zip"
    verify_players(players, android)
    for entry in platforms:
        hub_download.verify_file(directory / entry["asset"], entry["sha256"], entry["size"])
    (directory / "blockloom-catalog.json").write_text(json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    combine(Path(sys.argv[1]))
