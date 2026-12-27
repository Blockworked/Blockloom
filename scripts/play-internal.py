#!/usr/bin/env python3
"""Check a Blockloom release locally or submit an update to Play internal testing."""

import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import re
import secrets
import ssl
import subprocess
import sys
import tempfile
import time
from urllib.parse import quote, urlsplit
import zipfile

TOKEN = "BLOCKLOOM_PLAY_ACCESS_TOKEN"
PUBLISHER = "androidpublisher.googleapis.com"


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def check(bundle, application_id=None, version_code=None, upload_sha256=None):
    report = json.loads(bundle.with_name("play-release.json").read_bytes())
    app = report["applicationId"]
    version = report["versionCode"]
    if not re.fullmatch(r"[a-zA-Z]\w*(?:\.[a-zA-Z]\w*)+", app, re.ASCII):
        raise ValueError("Invalid application ID: check the Play release report")
    if type(version) is not int or not 1 <= version <= 2_100_000_000:
        raise ValueError("Invalid version code: rebuild with an unused Play version")
    if application_id is not None and app != application_id:
        raise ValueError("Unexpected game: check --app against the Play Console package name")
    if version_code is not None and version != version_code:
        raise ValueError("Unexpected release: check --version-code against the build report")
    if bundle.suffix.lower() != ".aab" or digest(bundle) != report["bundleSha256"]:
        raise ValueError("Bundle checksum mismatch: use the signed AAB beside its original report")
    abis = report["abis"]
    if (abis not in (["arm64-v8a"], ["arm64-v8a", "x86_64"]) or report["nativePageSize"] != 16384
            or type(report["verifiedSplits"]) is not int or report["verifiedSplits"] < 2
            or report["targetSdk"] < 36 or report["bundleBytes"] != bundle.stat().st_size):
        raise ValueError("Missing Android delivery checks: export the game again with Blockloom")
    pem = bundle.with_name("upload-certificate.pem").read_text(encoding="ascii")
    fingerprint = hashlib.sha256(ssl.PEM_cert_to_DER_cert(pem)).hexdigest()
    if fingerprint != report["uploadCertificateSha256"]:
        raise ValueError("Upload certificate mismatch: use the public certificate from this release")
    if upload_sha256 is not None and upload_sha256.replace(":", "").lower() != fingerprint:
        raise ValueError("Unexpected upload key: compare the upload certificate with Play Console")
    if report["nativeDebugSymbolsSha256"]:
        if digest(bundle.with_name("native-debug-symbols.zip")) != report["nativeDebugSymbolsSha256"]:
            raise ValueError("Crash symbols mismatch: use the symbols archive from this release")
    with zipfile.ZipFile(bundle) as archive:
        names = set(archive.namelist())
        needed = {"base/manifest/AndroidManifest.xml", "base/assets/game.pack",
                  "META-INF/MANIFEST.MF"}
        needed.update(f"base/lib/{abi}/libblockloom_runtime.so" for abi in abis)
        xr = report.get("androidXr", False)
        if type(xr) is not bool or xr != any(name.endswith("/libopenxr_loader.so") for name in names):
            raise ValueError("Unexpected XR configuration: select the original bundle and its matching report")
        if xr:
            needed.update(f"base/lib/{abi}/libopenxr_loader.so" for abi in abis)
            manifest = archive.read("base/manifest/AndroidManifest.xml")
            if not all(value in manifest for value in (b"android.software.xr.api.openxr", b"libopenxr.google.so",
                                                        b"XR_ACTIVITY_START_MODE_FULL_SPACE_UNMANAGED")):
                raise ValueError("Missing Android XR configuration: export a headset bundle again")
        needed.update("BUNDLE-METADATA/com.android.tools.build.debugsymbols/" + lib + ".sym"
                      for lib in report["nativeDebugSymbols"])
        signed = any(name.startswith("META-INF/") and name.endswith((".RSA", ".DSA", ".EC"))
                     and name.rsplit(".", 1)[0] + ".SF" in names for name in names)
        if not signed or len(names) != len(archive.infolist()) or not needed.issubset(names):
            raise ValueError("Incomplete AAB: rebuild the Google Play bundle and its crash symbols")
        for pack in report["installTimeAssetPacks"]:
            prefix = pack["name"] + "/"
            media = [f for f in archive.infolist() if f.filename.startswith(prefix + "assets/") and not f.is_dir()]
            if (prefix + "manifest/AndroidManifest.xml" not in names or not media
                    or len(media) != pack["files"] or sum(f.file_size for f in media) != pack["bytes"]):
                raise ValueError("Media pack mismatch: check the AAB and the original release report")
    return report


def verify_signature(bundle):
    """Verify every signed entry against the exported public certificate."""
    env = {k: v for k, v in os.environ.items() if k not in (
        TOKEN, "BLOCKLOOM_ANDROID_KEY_PASS", "BLOCKLOOM_ANDROID_STORE_PASS")}
    env["BLOCKLOOM_CHECK_PASS"] = secrets.token_hex(24)
    with tempfile.TemporaryDirectory(prefix="blockloom signature ") as temp:
        cert = bundle.resolve().with_name("upload-certificate.pem")
        trust = ["-keystore", str(Path(temp) / "public.p12"), "-storepass:env", "BLOCKLOOM_CHECK_PASS"]
        for command in (
            ["keytool", "-importcert", "-noprompt", "-alias", "upload", "-file", str(cert), *trust],
            ["jarsigner", "-verify", "-strict", *trust, str(bundle.resolve()), "upload"],
        ):
            try:
                result = subprocess.run(command, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                        stderr=subprocess.STDOUT, env=env)
            except FileNotFoundError as e:
                raise ValueError(f"Missing {command[0]}: add JDK 25 to PATH") from e
            if result.returncode:
                raise ValueError(f"Signature check failed in {command[0]}: use the original signed AAB and its upload certificate")


def compare(current, previous):
    if current["applicationId"] != previous["applicationId"]:
        raise ValueError("Application ID changed: select the previous release of this game")
    if current.get("androidXr", False) != previous.get("androidXr", False):
        raise ValueError("Device type changed: select the previous release on the same Play track")
    if current["versionCode"] <= previous["versionCode"]:
        raise ValueError("Version code did not increase: rebuild the update with a higher code")
    if current["uploadCertificateSha256"] != previous["uploadCertificateSha256"]:
        raise ValueError("Upload key changed: check the registered certificate in Play Console")
    if current["targetSdk"] < previous["targetSdk"]:
        raise ValueError("Target SDK decreased: rebuild with an up-to-date editor")
    warnings = []
    if current["minSdk"] > previous["minSdk"]:
        warnings.append("The minimum Android version increased. Check device coverage in Play Console.")
    removed = set(previous["abis"]) - set(current["abis"])
    if removed:
        warnings.append("Review removed ABIs in the device catalog: " + ", ".join(sorted(removed)))
    added = set(current["permissions"]) - set(previous["permissions"])
    if added:
        warnings.append("Review new permissions and Data safety disclosures: " + ", ".join(sorted(added)))
    return warnings


class Publisher:
    CHUNK = 16 * 1024 * 1024

    def __init__(self, token):
        if not token or any(char.isspace() for char in token):
            raise ValueError(f"Missing or invalid access token: set {TOKEN} for Google Play")
        self.token = token

    def _request(self, host, method, path, body, headers):
        connection = http.client.HTTPSConnection(host, timeout=300)
        try:
            headers = {"Authorization": f"Bearer {self.token}", "Accept": "application/json", **headers}
            connection.request(method, path, body, headers)
            response = connection.getresponse()
            raw = response.read()
            return response.status, {k.lower(): v for k, v in response.getheaders()}, raw
        finally:
            connection.close()

    def _check(self, status, raw):
        if not 200 <= status < 300:
            try:
                hint = json.loads(raw)["error"]["message"].replace(self.token, "[redacted]")
            except (KeyError, TypeError, ValueError, AttributeError):
                hint = "Check Play Console and the publishing account's access"
            raise RuntimeError(f"Play returned HTTP {status}: {hint}")
        return json.loads(raw) if raw else {}

    def __call__(self, method, path, data=None):
        if isinstance(data, Path):
            return self._upload(path, data)
        body = None if data is None else json.dumps(data).encode()
        status, _, raw = self._request(PUBLISHER, method, path, body, {"Content-Type": "application/json"})
        return self._check(status, raw)

    def _upload(self, path, file):
        with file.open("rb") as stream:
            size = os.fstat(stream.fileno()).st_size
            status, headers, raw = self._request(PUBLISHER, "POST", path, b"", {
                "X-Upload-Content-Type": "application/octet-stream", "X-Upload-Content-Length": str(size)})
            self._check(status, raw)
            location = urlsplit(headers.get("location", ""))
            # Keep the OAuth header and session URL on the Publisher service.
            if (location.scheme != "https" or location.netloc not in (PUBLISHER, "www.googleapis.com")
                    or location.path not in (path.split("?")[0], path.split("?")[0].removeprefix("/resumable"))
                    or not location.query or location.fragment):
                raise RuntimeError("Invalid upload session URL: check the Google Play service and retry")
            return self._transfer(stream, size, location.netloc, location.path + "?" + location.query)

    def _transfer(self, stream, size, host, session):
        offset = retries = 0
        probe = False
        while offset < size:
            block = b""
            content_range = f"bytes */{size}"
            if not probe:
                stream.seek(offset)
                block = stream.read(min(self.CHUNK, size - offset))
                if not block:
                    raise ValueError("Bundle changed during upload: recheck the original release")
                content_range = f"bytes {offset}-{offset + len(block) - 1}/{size}"
            try:
                status, headers, raw = self._request(host, "PUT", session, block, {
                    "Content-Type": "application/octet-stream", "Content-Length": str(len(block)),
                    "Content-Range": content_range})
            except (OSError, http.client.HTTPException):
                status = 503
            if status == 429 or 500 <= status < 600:
                if retries >= 5:
                    raise RuntimeError("Upload repeatedly interrupted: check your network and Play Console")
                time.sleep(2 ** retries)
                retries += 1
                probe = True
                continue
            if status != 308:
                return self._check(status, raw)
            received = headers.get("range")
            match = re.fullmatch(r"(?:bytes=)?0-(\d+)", received or "")
            if received and not match:
                raise RuntimeError("Invalid upload range: review the edit in Play Console")
            next_offset = int(match[1]) + 1 if match else 0
            if not offset <= next_offset < size or (not probe and next_offset > offset + len(block)):
                raise RuntimeError("Unexpected upload progress: review the edit in Play Console")
            if next_offset > offset:
                retries = 0
            elif not probe:
                if retries >= 5:
                    raise RuntimeError("Upload stalled: check the connection and retry")
                time.sleep(2 ** retries)
                retries += 1
            offset = next_offset
            probe = False
        raise ValueError("Missing bundle data: export a new release")


def submit(call, bundle, report, commit, notes=None, locale="en-US"):
    """Only an existing internal test track can be changed. No production path."""
    app = report["applicationId"]
    version = report["versionCode"]
    base = f"/androidpublisher/v3/applications/{app}/edits"
    edit_id = call("POST", base, {})["id"]
    if not edit_id:
        raise RuntimeError("Missing Play edit ID: check access to the existing app")
    edit = base + "/" + quote(edit_id, safe="")
    committed = False
    try:
        tracks = call("GET", edit + "/tracks").get("tracks", [])
        allowed = {"android_xr:qa"} if report.get("androidXr") else {"internal", "qa"}
        internal = [t for t in tracks if t["track"] in allowed]
        if len(internal) != 1:
            raise ValueError("Cannot identify one internal track: check internal testing in Play Console")
        if any(r["status"] != "completed" for r in internal[0].get("releases", [])):
            raise ValueError("Internal track has a pending release: review it in Play Console first")
        if any(int(code) >= version for t in tracks for release in t.get("releases", [])
               for code in release.get("versionCodes", [])):
            raise ValueError("Version code already used or behind a track: increase it and rebuild")
        result = call("POST", "/resumable/upload" + edit + "/bundles?uploadType=resumable", bundle)
        if result["sha256"].lower() != report["bundleSha256"] or int(result["versionCode"]) != version:
            raise ValueError("Play received a different build: check the AAB and release report")
        track = internal[0]["track"]
        release = {"status": "completed", "versionCodes": [str(version)]}
        if notes:
            release["releaseNotes"] = [{"language": locale, "text": notes}]
        call("PUT", edit + "/tracks/" + track, {"track": track, "releases": [release]})
        call("POST", edit + ":validate")
        if commit:
            call("POST", edit + ":commit")
            committed = True
    finally:
        if not committed:
            try:
                call("DELETE", edit)
            except (OSError, RuntimeError, http.client.HTTPException, ValueError) as error:
                print(f"Could not discard the edit ({error}): check Play Console before retrying",
                      file=sys.stderr)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("--app", help="Expected application ID, required for remote operations")
    parser.add_argument("--version-code", type=int, help="Expected release, required for remote operations")
    parser.add_argument("--upload-sha256", help="Expected SHA-256 upload certificate fingerprint from Play Console")
    parser.add_argument("--previous", type=Path, help="Compare with the previous signed AAB and its release report")
    parser.add_argument("--verify-signature", action="store_true",
                        help="Use the JDK to verify the signature against the public certificate")
    parser.add_argument("--notes", type=Path, help="Text file containing release notes")
    parser.add_argument("--locale", default="en-US")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--validate", action="store_true", help="Upload and validate a Play edit, then discard it")
    mode.add_argument("--send-internal", action="store_true", help="Release to the existing internal test track")
    args = parser.parse_args(argv)
    remote = args.validate or args.send_internal
    if remote and (not args.app or args.version_code is None):
        parser.error("Missing release identity: provide both --app and --version-code")
    report = check(args.bundle, args.app, args.version_code, args.upload_sha256)
    print(f"{report['applicationId']}  version {report['versionCode']}  SHA-256 {report['bundleSha256']}")
    print(f"Upload certificate SHA-256 {report['uploadCertificateSha256']}")
    if report.get("androidXr"):
        print("Android XR only. Updates use the dedicated Android XR internal test track.")
    comparison = compare(report, check(args.previous)) if args.previous else []
    for warning in [*report.get("warnings", []), *comparison]:
        print(warning, file=sys.stderr)
    publisher = Publisher(os.environ.get(TOKEN)) if remote else None
    if remote or args.verify_signature:
        verify_signature(args.bundle)
        if args.previous:
            verify_signature(args.previous)
        print("Verified the bundle signature against the public upload certificate.")
    if not remote:
        print("Local release checks passed. No network requests made.")
        return
    notes = args.notes.read_text(encoding="utf-8").strip() if args.notes else None
    submit(publisher, args.bundle, report, args.send_internal, notes, args.locale)
    print("Submitted to internal testing." if args.send_internal else "Play validated the edit. No release committed.")


if __name__ == "__main__":
    try:
        main()
    except (KeyError, OSError, RuntimeError, TypeError, ValueError, http.client.HTTPException, zipfile.BadZipFile) as error:
        sys.exit(f"Play release failed ({error}): check the files and Play Console before retrying")
