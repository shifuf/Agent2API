#!/usr/bin/env python3
"""Exercise official signed Kuku installs across a real gateway process crash.

Run on Linux or WSL with the matching agent2api-server binary. Every scenario
uses an empty temporary data directory and an ephemeral loopback port.
"""

import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import secrets
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
from urllib.parse import urlencode


CATALOG_URL = "https://cdn.agent2api.dev/agent2api/feeds/plugins/catalog.json"
PACK_ID = "agent2api-wasm-kuku"
OLD_VERSION = "0.1.2-beta.1"
NEW_VERSION = "0.1.5"


def emit(event, **details):
    print(json.dumps({"event": event, **details}, ensure_ascii=False), flush=True)


def download(url):
    return subprocess.run(
        ["curl", "-fsSL", "--retry", "2", "--max-time", "90", url],
        check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    ).stdout


def official_packages():
    catalog = json.loads(download(CATALOG_URL))
    plugin = next(item for item in catalog["plugins"] if item["id"] == PACK_ID)
    packages = {}
    for version in [OLD_VERSION, NEW_VERSION]:
        release = next(item for item in plugin["releases"]
                       if item["tag_name"] == "wasm-kuku-v" + version)
        asset = next(item for item in release["assets"]
                     if item["name"].endswith("-wasm32-unknown-unknown.zip"))
        payload = download(asset["browser_download_url"])
        sha256 = hashlib.sha256(payload).hexdigest()
        if asset["digest"] != "sha256:" + sha256 or len(payload) != asset["size"]:
            raise AssertionError("Official ZIP does not match catalog size/SHA-256")
        packages[version] = {"payload": payload, "sha256": sha256}
        emit("official-package", catalogRevision=catalog["revision"], id=PACK_ID,
             version=version, sha256=sha256, size=len(payload))
    return packages


def record_summary(record):
    return {name: record.get(name) for name in
            ["id", "version", "sha256", "enabled", "providers", "installed_at"]}


def files_digest(directory):
    result = {}
    for file in sorted(directory.rglob("*")):
        if file.is_file():
            result[file.relative_to(directory).as_posix()] = hashlib.sha256(file.read_bytes()).hexdigest()
    return result


class Gateway:
    def __init__(self, binary, directory, timeout):
        self.binary = binary
        self.directory = directory
        self.timeout = timeout
        with socket.socket() as reservation:
            reservation.bind(("127.0.0.1", 0))
            self.port = reservation.getsockname()[1]
        if self.port == 3065:
            raise AssertionError("The disposable gateway cannot use port 3065")
        self.key = secrets.token_hex(24)
        self.env = {name: value for name, value in os.environ.items()
                    if not name.startswith(("AGENT2API_", "WORKBUDDY_"))}
        self.env.update({
            "AGENT2API_PROXY_HOME": str(directory),
            "AGENT2API_HOST": "127.0.0.1",
            "AGENT2API_PROXY_PORT": str(self.port),
            "AGENT2API_PROXY_API_KEY": self.key,
            "AGENT2API_CAPTCHA_ENABLED": "0",
            "AGENT2API_SELF_UPDATE": "0",
            "AGENT2API_WINDOWS_UPDATE": "0",
        })
        self.process = None
        self.log = (directory / "gateway.log").open("ab")

    def request(self, method, path, body=None):
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=self.timeout)
        headers = {"x-api-key": self.key}
        if body is not None:
            headers["Content-Type"] = "application/zip"
        try:
            connection.request(method, path, body=body, headers=headers)
            response = connection.getresponse()
            data = response.read()
            if response.status != 200:
                raise AssertionError(f"{method} {path} returned {response.status}: {data[:500]!r}")
            if path == "/health":
                return data
            value = json.loads(data)
            if value.get("success") is not True:
                raise AssertionError(f"Gateway operation failed: {value}")
            return value["data"]
        finally:
            connection.close()

    def start(self):
        self.process = subprocess.Popen(
            [str(self.binary)], cwd=self.directory, env=self.env,
            stdin=subprocess.DEVNULL, stdout=self.log, stderr=subprocess.STDOUT,
        )
        deadline = time.monotonic() + self.timeout
        while time.monotonic() < deadline:
            if self.process.poll() is not None:
                raise AssertionError(f"Gateway exited during startup: {self.process.returncode}")
            try:
                if json.loads(self.request("GET", "/health")).get("status") in {"ok", "degraded"}:
                    return
            except (OSError, http.client.HTTPException):
                pass
            time.sleep(0.05)
        raise AssertionError("Disposable gateway health check timed out")

    def stop(self):
        if self.process is None or self.process.poll() is not None:
            return
        self.process.terminate()
        try:
            self.process.wait(timeout=15)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait(timeout=10)

    def close(self):
        self.stop()
        self.log.close()

    def record(self):
        registry = json.loads((self.directory / "plugins/plugins.json").read_bytes())
        return next(item for item in registry["packs"] if item["id"] == PACK_ID)

    def version_directory(self, version):
        return self.directory / "plugins" / PACK_ID / version

    def install(self, version, package):
        query = urlencode({"expected_id": PACK_ID, "expected_version": version,
                           "expected_sha256": package["sha256"]})
        return self.request("POST", "/api/plugins/install?" + query, package["payload"])

    def ready_pack(self):
        deadline = time.monotonic() + self.timeout
        while time.monotonic() < deadline:
            snapshot = self.request("GET", "/api/plugins?scope=installed")
            pack = next((item for item in snapshot["packs"] if item["id"] == PACK_ID), None)
            if pack and pack["enabled"] and (snapshot.get("host") or {}).get("ready"):
                return pack
            time.sleep(0.05)
        raise AssertionError("Installed Kuku host did not become ready")


def crash_during_install(gateway, version, package, previous, pending_marker):
    completed = threading.Event()
    outcome = {}

    def upload():
        try:
            gateway.install(version, package)
            outcome["response"] = "completed"
        except Exception as error:
            outcome["error"] = type(error).__name__
        finally:
            completed.set()

    worker = threading.Thread(target=upload, daemon=True)
    worker.start()
    deadline = time.monotonic() + gateway.timeout
    while time.monotonic() < deadline:
        try:
            current = gateway.record()
        except (OSError, ValueError, StopIteration):
            continue
        if current == previous:
            if completed.is_set():
                raise AssertionError(f"Install ended before writing its pending registry: {outcome}")
            time.sleep(0.0005)
            continue
        # Freeze only the child created above to inspect the exact crash boundary.
        os.kill(gateway.process.pid, signal.SIGSTOP)
        os.waitpid(gateway.process.pid, os.WUNTRACED)
        if completed.is_set():
            os.kill(gateway.process.pid, signal.SIGCONT)
            raise AssertionError(f"Install HTTP response preceded the crash boundary: {outcome}")
        journal_path = gateway.directory / "plugins" / pending_marker if pending_marker else None
        journal = json.loads(journal_path.read_bytes()) if journal_path else None
        if journal is not None and (journal["phase"] != "pending"
                                    or journal["id"] != PACK_ID
                                    or journal["version"] != version
                                    or journal["sha256"] != package["sha256"]
                                    or journal["previous"] != previous):
            os.kill(gateway.process.pid, signal.SIGCONT)
            raise AssertionError("Install no longer has the expected pending transaction journal")
        emit("crash-boundary", pid=gateway.process.pid, record=record_summary(current),
             httpReturned=False, pendingMarker=bool(pending_marker))
        gateway.process.kill()
        exit_code = gateway.process.wait(timeout=10)
        worker.join(timeout=gateway.timeout + 1)
        if exit_code != -signal.SIGKILL or worker.is_alive() or "error" not in outcome:
            raise AssertionError(f"Expected SIGKILL and disconnected upload, got {exit_code}, {outcome}")
        if journal_path and json.loads(journal_path.read_bytes()) != journal:
            raise AssertionError("Transaction journal changed at the SIGKILL boundary")
        emit("process-killed", exitCode=exit_code, upload=outcome,
             journalPhase=journal["phase"] if journal else None)
        return
    raise AssertionError("Did not observe a pending registry change before timeout")


def scenario(binary, packages, name, timeout, pending_marker):
    with tempfile.TemporaryDirectory(prefix="agent2api-install-crash-") as temporary:
        gateway = Gateway(binary, Path(temporary), timeout)
        try:
            gateway.start()
            gateway.install(OLD_VERSION, packages[OLD_VERSION])
            gateway.ready_pack()
            previous = gateway.record()
            old_directory = gateway.version_directory(OLD_VERSION)
            old_inode = old_directory.stat().st_ino
            old_files = files_digest(old_directory)
            emit("installed-baseline", scenario=name, record=record_summary(previous),
                 versionDirectoryInode=old_inode, fileCount=len(old_files))

            if name == "committed":
                gateway.install(NEW_VERSION, packages[NEW_VERSION])
                gateway.ready_pack()
                expected = gateway.record()
                if expected["version"] != NEW_VERSION or expected["sha256"] != packages[NEW_VERSION]["sha256"]:
                    raise AssertionError("Successful install did not save the requested official package")
                gateway.stop()
            else:
                target = OLD_VERSION if name == "same-version" else NEW_VERSION
                crash_during_install(gateway, target, packages[target], previous, pending_marker)
                expected = previous

            gateway.start()
            pack = gateway.ready_pack()
            actual = gateway.record()
            emit("restarted", scenario=name, record=record_summary(actual),
                 apiVersion=pack["version"], enabled=pack["enabled"], hostReady=True)
            if actual != expected:
                raise AssertionError(f"Registry differs after restart. Expected {record_summary(expected)}, got {record_summary(actual)}")
            if pack["version"] != expected["version"] or not pack["enabled"]:
                raise AssertionError("Restarted API did not expose the expected enabled version")
            if name != "committed":
                if old_directory.stat().st_ino != old_inode or files_digest(old_directory) != old_files:
                    raise AssertionError("Crash recovery did not restore the original version directory and files")
                if name == "upgrade" and gateway.version_directory(NEW_VERSION).exists():
                    raise AssertionError("Uncommitted new version directory remains after recovery")
            if pending_marker and (gateway.directory / "plugins" / pending_marker).exists():
                raise AssertionError("Completed recovery left a pending transaction marker")
            emit("passed", scenario=name)
        except Exception:
            gateway.log.flush()
            lines = (Path(temporary) / "gateway.log").read_text(errors="replace").splitlines()
            emit("gateway-log-tail", scenario=name, lines=lines[-20:])
            raise
        finally:
            gateway.close()
    emit("cleaned", scenario=name, gatewayStopped=True, temporaryDataRemoved=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server", type=Path, required=True)
    parser.add_argument("--scenario", choices=["all", "upgrade", "same-version", "committed"], default="all")
    parser.add_argument("--timeout", type=float, default=120)
    parser.add_argument("--pending-marker", help="Transaction file relative to the plugins directory")
    args = parser.parse_args()
    if sys.platform != "linux":
        parser.error("Run this SIGKILL regression on Linux or WSL")
    binary = args.server.resolve(strict=True)
    packages = official_packages()
    names = ["upgrade", "same-version", "committed"] if args.scenario == "all" else [args.scenario]
    failures = []
    for name in names:
        try:
            scenario(binary, packages, name, args.timeout, args.pending_marker)
        except Exception as error:
            failures.append(name)
            emit("failed", scenario=name, error=str(error))
    emit("summary", passed=len(names) - len(failures), failed=failures)
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
