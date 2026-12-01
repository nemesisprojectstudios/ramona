#!/usr/bin/env python3
"""Example ramona daemon client (standard library only).

Starts the ramona daemon, talks to it over its loopback JSON-lines
protocol, and shuts it down on exit. Download a ramona release binary
from https://github.com/nemesisprojectstudios/ramona/releases and point
RAMONA_BIN at it, or build one with `cargo build --release`.

Protocol: one JSON object per line; every response has an "ok" field.
"""

import json
import os
import socket
import subprocess
import sys
import time

RAMONA_BIN = os.environ.get("RAMONA_BIN", "./ramona")
RAMONA_PORT = int(os.environ.get("RAMONA_PORT", "48765"))


class RamonaError(RuntimeError):
    pass


class Ramona:
    """Context manager owning one ramona daemon process and connection."""

    def __init__(self, binary=RAMONA_BIN, port=RAMONA_PORT, connect_timeout=10.0):
        self.port = port
        self.proc = subprocess.Popen(
            [binary, "--daemon", "--port", str(port)],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        self.sock = None
        try:
            self._connect(connect_timeout)
        except Exception:
            self.proc.terminate()
            raise

    def _connect(self, timeout):
        deadline = time.time() + timeout
        while time.time() < deadline:
            if self.proc.poll() is not None:
                raise RamonaError(f"ramona exited with code {self.proc.returncode}")
            try:
                self.sock = socket.create_connection(("127.0.0.1", self.port), timeout=2)
                return
            except OSError:
                time.sleep(0.1)
        raise RamonaError(f"timed out connecting to 127.0.0.1:{self.port}")

    def call(self, **req):
        """Sends one request object and returns the response object."""
        if self.sock is None:
            raise RamonaError("not connected")
        self.sock.sendall((json.dumps(req) + "\n").encode())
        buf = b""
        while not buf.endswith(b"\n"):
            chunk = self.sock.recv(65536)
            if not chunk:
                raise RamonaError("connection closed by daemon")
            buf += chunk
        reply = json.loads(buf)
        if not reply.get("ok"):
            raise RamonaError(reply.get("error", "unknown error"))
        return reply

    # Convenience wrappers -------------------------------------------------

    def processes(self):
        return self.call(cmd="list_processes")["processes"]

    def attach(self, pid):
        return self.call(cmd="attach", pid=pid)

    def detach(self):
        return self.call(cmd="detach")

    def load_map(self, content, name=None):
        """Loads an offsetmap in any supported format (json/txt/hpp/cs)."""
        req = {"cmd": "load_map", "content": content}
        if name:
            req["name"] = name
        return self.call(**req)

    def load_map_file(self, path, name=None):
        with open(path, "r", encoding="utf-8") as f:
            return self.load_map(f.read(), name)

    def offsets(self, filter=""):
        return self.call(cmd="list_offsets", filter=filter)["offsets"]

    def set_base(self, addr):
        return self.call(cmd="set_base", addr=addr)

    def peek(self, target=None, addr=None, type=None):
        """target="Group::Field" (uses the loaded offsetmap) or raw addr."""
        req = {"cmd": "peek"}
        req["target" if target is not None else "addr"] = target if target is not None else addr
        if type:
            req["type"] = type
        return self.call(**req)

    def poke(self, value, target=None, addr=None):
        req = {"cmd": "poke", "value": value}
        req["target" if target is not None else "addr"] = target if target is not None else addr
        return self.call(**req)

    def shutdown(self):
        if self.sock is not None:
            try:
                self.call(cmd="shutdown")
            except (OSError, RamonaError):
                pass
            self.sock.close()
            self.sock = None

    def stop(self):
        self.shutdown()
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.proc.kill()

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.stop()


def main():
    demo_map = (
        "# offsets.txt style map for the demo\n"
        "TaskScheduler::MaxFPS = 0x1000\n"
        "Humanoid::Health = 0x184\n"
    )
    with Ramona() as ramona:
        print("ping:", ramona.call(cmd="ping"))
        procs = ramona.processes()
        print(f"{len(procs)} processes visible, e.g.:", procs[:3])
        print("map:", ramona.load_map(demo_map, name="demo"))
        print("health offsets:", ramona.offsets(filter="health"))
        # To peek/poke, attach to a target process first:
        #   ramona.attach(1234)
        #   print(ramona.peek(target="Humanoid::Health"))
        #   ramona.poke("100", target="Humanoid::Health")
    print("daemon shut down cleanly")


if __name__ == "__main__":
    sys.exit(main())
