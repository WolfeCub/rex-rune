#!/usr/bin/env python3
"""Verify the production undo-close worker on disposable API 21, 13, 37 and 41 servers.

Build `cargo build --locked --no-default-features --example undo_close_probe`.
Pass that executable and the exact Rex server executables: an API 21 server, optionally an
API 13 server, and with --api37 or --api41 a server where closes carry `undoable_for_secs`.
No default Rex, HOME, socket, or interactive desktop is used.
"""
import argparse
import os
from pathlib import Path
import subprocess
import tempfile
import time


def run(probe, rex, revision):
    with tempfile.TemporaryDirectory(prefix="rex-undo-close-") as directory:
        root = Path(directory).resolve()
        socket = root / "rex.sock"
        endpoint = f"unix://{socket}"
        env = {
            key: value for key, value in os.environ.items()
            if not key.startswith(("REX_", "XDG_"))
            and key not in ("DISPLAY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "SSH_AUTH_SOCK")
        }
        for key in ("HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME", "XDG_RUNTIME_DIR", "TMPDIR"):
            folder = root / key.lower()
            folder.mkdir(mode=0o700)
            env[key] = str(folder)
        config = root / "empty.lua"
        config.touch()
        log = root / "server.log"
        with log.open("w") as out:
            server = subprocess.Popen([
                rex, "server", "run", "--listen", endpoint, "--restore=false",
                "--config", str(config), "--state-dir", str(root / "rex-state"),
            ], cwd=root, env=env, stdout=out, stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic() + 10
            while not socket.is_socket():
                if server.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError(f"API {revision}: private server did not start")
                time.sleep(0.05)
            subprocess.run([probe, endpoint, str(revision)], cwd=root, env=env, check=True, timeout=60)
        except Exception:
            print(log.read_text())
            raise
        finally:
            if server.poll() is None:
                server.terminate()
                try:
                    server.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    server.kill()
                    server.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("probe", type=Path)
    parser.add_argument("api21", type=Path)
    parser.add_argument("api13", type=Path, nargs="?")
    parser.add_argument("--api37", type=Path)
    parser.add_argument("--api41", type=Path)
    args = parser.parse_args()
    servers = [(args.api21, 21), (args.api13, 13), (args.api37, 37), (args.api41, 41)]
    servers = [(path, revision) for path, revision in servers if path is not None]
    resolved = [(path.resolve(strict=True), revision) for path, revision in servers]
    if Path("/usr/bin/rex") in [path.absolute() for path, _ in servers] + [p for p, _ in resolved]:
        parser.error("pass the disposable server binaries, not the installed Rex")
    probe = args.probe.resolve(strict=True)
    for rex, revision in resolved:
        run(probe, rex, revision)
