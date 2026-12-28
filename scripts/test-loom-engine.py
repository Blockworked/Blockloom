#!/usr/bin/env python3
"""Offline tests for the tagged release's Loom registration."""

import gzip
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile

spec = importlib.util.spec_from_file_location("loom_engine", Path(__file__).with_name("loom-engine.py"))
loom = importlib.util.module_from_spec(spec)
spec.loader.exec_module(loom)


class Bucket:
    class exceptions:
        class NoSuchKey(Exception):
            pass

    def __init__(self):
        self.objects = {}

    def get_object(self, *, Bucket, Key):
        if Key not in self.objects:
            raise self.exceptions.NoSuchKey()
        return {"Body": io.BytesIO(self.objects[Key])}

    def put_object(self, *, Bucket, Key, Body, ContentType, IfNoneMatch=None):
        if Bucket == loom.BUCKET and Key == "engines/current.json" and IfNoneMatch is None:
            self.objects[Key] = Body
            return
        if Bucket != loom.BUCKET or IfNoneMatch != "*" or Key in self.objects:
            raise AssertionError("unsafe write")
        self.objects[Key] = Body


class EngineTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        entries = [b"player.js", b"glue", b"player-worker.js", b"worker", b"player.wasm", b"\0asm"]
        self.raw = b"".join(len(field).to_bytes(4, "little") + field for field in entries)
        self.data = gzip.compress(self.raw)
        self.name = f"player-{hashlib.sha256(self.data).hexdigest()}.pack"
        self.pack = self.root / "engines" / self.name
        self.pack.parent.mkdir()
        self.pack.write_bytes(self.data)
        self.html = b'<script nonce="LOOM_NONCE">window.blockloomReady = true;</script></body></html>'
        self.frame = self.pack.with_suffix(".pack.html")
        self.frame.write_bytes(self.html)

    def test_only_the_matching_pair_can_ship(self):
        self.assertEqual(loom.pair(self.root), (self.name, self.data, self.html))
        self.frame.write_bytes(b"bad")
        with self.assertRaisesRegex(ValueError, "launcher"):
            loom.pair(self.root)
        self.pack.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "digest"):
            loom.pair(self.root)
        self.pack.with_name("opening.pack").touch()
        with self.assertRaisesRegex(ValueError, "Unexpected engine files"):
            loom.pair(self.root)
        for data in [self.raw[:-1], self.raw + b"game", self.raw.replace(b"player.js", b"assets.js")]:
            with self.assertRaises(ValueError):
                loom.player_entries(gzip.compress(data))

    def test_all_editors_must_ship_the_same_player_and_web_target(self):
        releases = [{"target": t, "asset": t + ".zip"} for t in ("linux", "windows", "macos")]
        entries = loom.player_entries(self.data)

        def package(release, glue=b"glue", std=True):
            with zipfile.ZipFile(self.root / release["asset"], "w") as editor:
                editor.writestr(f"players/{loom.TARGET}/blockloom_runtime.js", glue)
                editor.writestr(f"players/{loom.TARGET}/blockloom_runtime_bg.wasm", b"\0asm")
                if std:
                    editor.writestr(f"tools/rust/lib/rustlib/{loom.TARGET}/lib/libstd-abc.rlib", b"std")
            data = (self.root / release["asset"]).read_bytes()
            release.update(size=len(data), sha256=hashlib.sha256(data).hexdigest())
            (self.root / "blockloom-catalog.json").write_text(json.dumps({"releases": releases}))

        for release in releases:
            package(release)
        loom.check_packages(self.root, entries)
        package(releases[-1], glue=b"different")
        with self.assertRaisesRegex(ValueError, "Different player"):
            loom.check_packages(self.root, entries)
        package(releases[-1], std=False)
        with self.assertRaisesRegex(ValueError, "standard library"):
            loom.check_packages(self.root, entries)

    def test_retry_interruption_and_conflict(self):
        client = Bucket()
        key = "engines/" + self.name
        client.objects["engines/older.pack"] = b"older"
        pair = loom.pair(self.root)
        loom.register(client, *pair)
        loom.register(client, *pair)
        del client.objects[key + ".html"]
        loom.register(client, *pair)
        self.assertEqual(client.objects, {key: self.data, key + ".html": self.html, "engines/older.pack": b"older"})
        client.objects[key + ".html"] = b"other"
        del client.objects[key]
        with self.assertRaisesRegex(ValueError, "Conflicting"):
            loom.register(client, *pair)
        self.assertNotIn(key, client.objects)

    def test_examples_switch_only_after_verification(self):
        client = Bucket()
        current = "engines/current.json"
        client.objects[current] = b"old"
        with patch.object(loom, "verify", side_effect=ValueError("invalid launcher")):
            with self.assertRaisesRegex(ValueError, "invalid launcher"):
                loom.register_examples(client, *loom.pair(self.root))
        self.assertEqual(client.objects[current], b"old")
        expected = {"file": self.name, "bytes": len(self.data)}
        with patch.object(loom, "verify"), patch.object(loom, "urlopen", return_value=io.BytesIO(json.dumps(expected).encode())):
            loom.register_examples(client, *loom.pair(self.root))
        self.assertEqual(json.loads(client.objects[current]), expected)

    def test_nonce_and_frame_must_match_the_served_policy(self):
        nonce = b"7" * 32
        served = self.html.replace(loom.NONCE, nonce)
        analytics = b'<script type="module" src="https://static.cloudflareinsights.com/beacon.min.js/abc"></script>\n'

        def verify(html, policy):
            response = io.BytesIO(html)
            response.headers = {"Content-Security-Policy": policy}
            with patch.object(loom, "urlopen", side_effect=[io.BytesIO(self.data), response]):
                loom.verify(self.name, self.data, self.html)

        policy = f"script-src 'nonce-{nonce.decode()}'; sandbox allow-scripts allow-pointer-lock"
        verify(served, policy)
        for bad in (self.html, served.replace(b"</body>", analytics + b"</body>"), served.replace(b"true", b"false")):
            with self.assertRaisesRegex(ValueError, "launcher"):
                verify(bad, policy)
        for bad_policy in (policy.split(";")[0], policy + " allow-same-origin"):
            with self.assertRaisesRegex(ValueError, "launcher"):
                verify(served, bad_policy)


if __name__ == "__main__":
    unittest.main()
