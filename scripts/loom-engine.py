#!/usr/bin/env python3
"""Stage a release player, check the packaged editors and register on Loom Canary."""

import argparse
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
from urllib.request import Request, urlopen
import zipfile

import hub_download

TARGET = "wasm32-unknown-unknown"
BUCKET = "blockloom-projects-canary"
SITE = "https://loom.canary.blockworked.com"
NONCE = b"LOOM_NONCE"


def stage(output):
    """Use the actual exporter so the worker glue and compression match the editor."""
    release = Path("target/release").resolve()
    with tempfile.TemporaryDirectory() as temporary:
        root = Path(temporary)
        location = json.dumps(str(root))
        commands = (f"create-project name=Loom location={location} mode=TwoD\n"
                    f"build-game path={location} target={TARGET} streamScenes=true\nexit\n")
        subprocess.run([release / "blockloom-shell", "--no-state"], input=commands, text=True,
                       env={**os.environ, "BLOCKLOOM_PLAYERS": str(release / "players"),
                            "BLOCKLOOM_DATA_DIR": str(root / "data"), "XDG_CONFIG_HOME": str(root / "config")},
                       check=True)
        subprocess.run(["node", "loom-site/apps/loom/scripts/stage-engine.mjs",
                        root / "Loom (Web)", output, "blockloom-core/src"], check=True)


def pair(output):
    directory = output / "engines"
    packs = list(directory.glob("player-*.pack"))
    if len(packs) != 1:
        raise ValueError("Expected one player: stage the release in a fresh directory")
    pack = packs[0]
    frame = directory / (pack.name + ".html")
    if set(directory.iterdir()) != {pack, frame} or pack.is_symlink() or frame.is_symlink():
        raise ValueError("Unexpected engine files: stage just the pack and launcher")
    if not 0 < pack.stat().st_size <= 96 * 1024**2 or not 0 < frame.stat().st_size <= 1024**2:
        raise ValueError("Unexpected engine size: check the release export")
    data, html = pack.read_bytes(), frame.read_bytes()
    if pack.name != f"player-{hashlib.sha256(data).hexdigest()}.pack":
        raise ValueError("Player digest mismatch: rebuild the release")
    if html.count(NONCE) != 1 or b'<script nonce="LOOM_NONCE">' not in html or b'window.blockloomReady' not in html:
        raise ValueError("Invalid launcher: check the pinned Loom bridge and template")
    return pack.name, data, html


def player_entries(data):
    # Mirror web_build::archive and reject any game data in the engine.
    with gzip.GzipFile(fileobj=io.BytesIO(data)) as stream:
        remaining = 512 * 1024**2

        def field():
            nonlocal remaining
            length = stream.read(4)
            size = int.from_bytes(length, "little")
            remaining -= 4 + size
            if len(length) != 4 or not size or remaining < 0:
                raise ValueError("Invalid player entry: rebuild the release")
            value = stream.read(size)
            if len(value) != size:
                raise ValueError("Invalid player entry: rebuild the release")
            return value

        entries = {}
        for name in ("player.js", "player-worker.js", "player.wasm"):
            if field() != name.encode():
                raise ValueError("Unexpected player entry: check the exporter")
            entries[name] = field()
        if stream.read(1) or not entries["player.wasm"].startswith(b"\0asm"):
            raise ValueError("Invalid player archive: check the exporter")
        return entries


def check_packages(directory, entries):
    releases = json.loads((directory / "blockloom-catalog.json").read_bytes())["releases"]
    if len(releases) != 3:
        raise ValueError("Missing platform: build all three editors")
    for release in releases:
        with hub_download.editor_archive(directory, release) as package, zipfile.ZipFile(package) as editor:
            lib = f"tools/rust/lib/rustlib/{TARGET}/lib/libstd-"
            if not any(name.startswith(lib) and name.endswith(".rlib") for name in editor.namelist()):
                raise ValueError(f"Missing Web standard library: install {TARGET} before packaging")
            for file, entry in (("blockloom_runtime.js", "player.js"), ("blockloom_runtime_bg.wasm", "player.wasm")):
                if editor.read(f"players/{TARGET}/{file}") != entries[entry]:
                    raise ValueError(f"Different player in {release['target']}: package the shared Web build")


def register(client, name, data, html):
    # Check both keys before completing an interrupted registration.
    pending = []
    for suffix, body, mime in [("", data, "application/octet-stream"), (".html", html, "text/html; charset=utf-8")]:
        key = "engines/" + name + suffix
        try:
            current = client.get_object(Bucket=BUCKET, Key=key)
        except client.exceptions.NoSuchKey:
            pending.append((key, body, mime))
        else:
            if current["Body"].read() != body:
                raise ValueError(f"Conflicting {key}: review the existing player before changing it")
    for key, body, mime in pending:
        client.put_object(Bucket=BUCKET, Key=key, Body=body, ContentType=mime, IfNoneMatch="*")
        print("Registered", key)


def verify(name, data, html):
    url = SITE + "/api/engines/" + name
    # Request bytes so the edge does not inject analytics into the frame.
    headers = {"User-Agent": "Blockloom-Release (+https://github.com/Blockworked/Blockloom)",
               "Accept": "application/octet-stream"}
    with urlopen(Request(url, headers=headers), timeout=60) as response:
        if response.read() != data:
            raise ValueError("Served player mismatch: check the Canary bucket")
    with urlopen(Request(url + "/frame", headers=headers), timeout=30) as response:
        policy = response.headers.get("Content-Security-Policy", "")
        nonce = re.search(r"'nonce-([0-9a-f]{32})'", policy)
        served = response.read()
        sandbox = "sandbox allow-scripts allow-pointer-lock" in map(str.strip, policy.split(";"))
        if not nonce or not sandbox or served != html.replace(NONCE, nonce[1].encode()):
            raise ValueError("Served launcher mismatch: check the Canary frame and nonce")
    print("Verified", url)


def register_examples(client, name, data, html):
    register(client, name, data, html)
    verify(name, data, html)
    # Switch the starters only after the sandbox and player both work on Canary.
    current = {"file": name, "bytes": len(data)}
    client.put_object(Bucket=BUCKET, Key="engines/current.json", Body=json.dumps(current).encode(),
                      ContentType="application/json")
    request = Request(SITE + "/api/engines/current", headers={"User-Agent": "Blockloom-Release"})
    with urlopen(request, timeout=30) as response:
        if json.load(response) != current:
            raise ValueError("Example player mismatch: check the Canary registry")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("stage", "check", "register", "verify"))
    parser.add_argument("directory", type=Path)
    parser.add_argument("--packages", type=Path)
    args = parser.parse_args()
    if args.action == "stage":
        stage(args.directory)
    name, data, html = pair(args.directory)
    entries = player_entries(data)
    if args.packages:
        check_packages(args.packages, entries)
    print(name, len(data), "bytes, launcher SHA-256", hashlib.sha256(html).hexdigest())
    if args.action == "register":
        import boto3
        from botocore.config import Config

        account = os.environ.get("LOOM_ACCOUNT_ID", "")
        if not re.fullmatch("[a-f0-9]{32}", account) or not all(
                os.environ.get(key) for key in ("AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY")):
            raise ValueError("Missing R2 configuration: set the loom-canary account and credentials")
        client = boto3.client("s3", region_name="auto", endpoint_url=f"https://{account}.r2.cloudflarestorage.com",
                              config=Config(request_checksum_calculation="when_required"))
        register_examples(client, name, data, html)
    elif args.action == "verify":
        verify(name, data, html)


if __name__ == "__main__":
    main()
