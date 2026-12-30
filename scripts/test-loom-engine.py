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
import zlib

spec = importlib.util.spec_from_file_location("loom_engine", Path(__file__).with_name("loom-engine.py"))
loom = importlib.util.module_from_spec(spec)
spec.loader.exec_module(loom)


class Bucket:
    class exceptions:
        class NoSuchKey(Exception):
            pass

    def __init__(self):
        self.objects = {}
        self.writes = []
        self.fail_on = None

    def get_object(self, *, Bucket, Key):
        if Key not in self.objects:
            raise self.exceptions.NoSuchKey()
        return {"Body": io.BytesIO(self.objects[Key])}

    def put_object(self, *, Bucket, Key, Body, ContentType, IfNoneMatch=None):
        if Key == self.fail_on:
            raise RuntimeError(f"interrupted write to {Key}")
        if Bucket == loom.BUCKET and Key == "engines/current.json" and IfNoneMatch is None:
            self.objects[Key] = Body
            self.writes.append(Key)
            return
        if Bucket != loom.BUCKET or IfNoneMatch != "*" or Key in self.objects:
            raise AssertionError("unsafe write")
        self.objects[Key] = Body
        self.writes.append(Key)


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

    def test_malformed_and_truncated_engine_packs_are_rejected(self):
        expected = {"player.js": b"glue", "player-worker.js": b"worker", "player.wasm": b"\0asm"}
        self.assertEqual(loom.player_entries(self.data), expected)

        def archive(entries):
            return b"".join(len(field).to_bytes(4, "little") + field for field in entries)

        fields = [b"player.js", b"glue", b"player-worker.js", b"worker", b"player.wasm", b"\0asm"]
        malformed = {
            "empty": b"",
            "truncated value": self.raw[:-1],
            "truncated header": self.raw[:3],
            "wrong entry": self.raw.replace(b"player.js", b"assets.js"),
            "zero length": b"\0\0\0\0" + self.raw,
            "oversized length": (512 * 1024**2).to_bytes(4, "little") + self.raw,
            "missing entry": archive(fields[:4]),
            "trailing data": self.raw + b"game",
            "bad wasm magic": self.raw.replace(b"\0asm", b"XXXX"),
        }
        for label, contents in malformed.items():
            with self.subTest(label=label):
                with self.assertRaises(ValueError):
                    loom.player_entries(gzip.compress(contents))

        corrupt = bytearray(self.data)
        corrupt[len(corrupt) // 2] ^= 0xFF
        for label, compressed in {
            "truncated gzip": self.data[:-4],
            "half gzip": self.data[:len(self.data) // 2],
            "not gzip": b"not a gzip archive",
            "corrupt deflate": bytes(corrupt),
        }.items():
            with self.subTest(label=label):
                with self.assertRaises((ValueError, EOFError, OSError, zlib.error)):
                    loom.player_entries(compressed)

    def test_mismatched_hashes_are_rejected(self):
        original = loom.pair(self.root)
        wrong = "player-" + "0" * 64 + ".pack"
        wrong_pack = self.pack.with_name(wrong)
        wrong_frame = wrong_pack.with_name(wrong + ".html")
        self.pack.rename(wrong_pack)
        self.frame.rename(wrong_frame)
        with self.assertRaisesRegex(ValueError, "digest"):
            loom.pair(self.root)
        wrong_pack.rename(self.pack)
        wrong_frame.rename(self.frame)
        self.assertEqual(loom.pair(self.root), original)

        nonce = b"7" * 32
        frame = io.BytesIO(self.html.replace(loom.NONCE, nonce))
        frame.headers = {"Content-Security-Policy":
                         f"script-src 'nonce-{nonce.decode()}'; sandbox allow-scripts allow-pointer-lock"}
        for index, served in enumerate((self.data[:-1], self.data + b"extra", b"different player")):
            with self.subTest(served=index):
                with patch.object(loom, "urlopen", side_effect=[io.BytesIO(served)]):
                    with self.assertRaisesRegex(ValueError, "Served player mismatch"):
                        loom.verify(self.name, self.data, self.html)
        with patch.object(loom, "urlopen", side_effect=[io.BytesIO(self.data), frame]):
            loom.verify(self.name, self.data, self.html)

    def test_interrupted_publication_is_retryable(self):
        client = Bucket()
        pack_key = "engines/" + self.name
        frame_key = pack_key + ".html"
        pair = loom.pair(self.root)

        client.fail_on = pack_key
        with self.assertRaisesRegex(RuntimeError, "interrupted"):
            loom.register(client, *pair)
        self.assertEqual(client.objects, {})
        self.assertEqual(client.writes, [])

        client.fail_on = frame_key
        with self.assertRaisesRegex(RuntimeError, "interrupted"):
            loom.register(client, *pair)
        self.assertEqual(client.objects, {pack_key: self.data})
        self.assertEqual(client.writes, [pack_key])

        client.fail_on = None
        client.writes.clear()
        loom.register(client, *pair)
        self.assertEqual(client.objects, {pack_key: self.data, frame_key: self.html})
        self.assertEqual(client.writes, [frame_key])

        client.objects = {pack_key: b"different"}
        client.writes.clear()
        with self.assertRaisesRegex(ValueError, "Conflicting"):
            loom.register(client, *pair)
        self.assertEqual(client.objects, {pack_key: b"different"})
        self.assertEqual(client.writes, [])

        client.objects = {frame_key: b"different"}
        client.writes.clear()
        with self.assertRaisesRegex(ValueError, "Conflicting"):
            loom.register(client, *pair)
        self.assertEqual(client.objects, {frame_key: b"different"})
        self.assertEqual(client.writes, [])

        current = "engines/current.json"
        client = Bucket()
        client.objects[current] = b"old"
        client.fail_on = frame_key
        with patch.object(loom, "verify") as verify:
            with self.assertRaisesRegex(RuntimeError, "interrupted"):
                loom.register_examples(client, *pair)
            verify.assert_not_called()
        self.assertEqual(client.objects, {current: b"old", pack_key: self.data})

        client.fail_on = None
        with patch.object(loom, "verify", side_effect=ValueError("invalid launcher")):
            with self.assertRaisesRegex(ValueError, "invalid launcher"):
                loom.register_examples(client, *pair)
        self.assertEqual(client.objects, {current: b"old", pack_key: self.data, frame_key: self.html})

        expected = {"file": self.name, "bytes": len(self.data)}
        response = io.BytesIO(json.dumps(expected).encode())
        client.fail_on = current
        with patch.object(loom, "verify"), \
                patch.object(loom, "urlopen", return_value=response) as urlopen:
            with self.assertRaisesRegex(RuntimeError, "interrupted"):
                loom.register_examples(client, *pair)
            urlopen.assert_not_called()
        self.assertEqual(client.objects[current], b"old")

        client.fail_on = None
        with patch.object(loom, "verify"), \
                patch.object(loom, "urlopen", return_value=io.BytesIO(json.dumps(expected).encode())):
            loom.register_examples(client, *pair)
        self.assertEqual(json.loads(client.objects[current]), expected)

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
