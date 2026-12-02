# ramona

A RAM analyser and memory offset explorer, written in native Rust.

ramona attaches to running processes to view, monitor, and edit their exact
in-memory values in real time. Memory values can be paired with names or IDs
through user-supplied **offsetmaps**, so a raw number at offset `0x184` becomes
`Humanoid::Health`.

## Status

`v0.2.1-alpha`

## Features

- Graphical interface (egui) with tabs: **Processes**, **Memory**,
  **Offsetmaps** — uniform-sized buttons and controls throughout
- Attach to any running process and watch a live table of memory values
  with auto-refresh at a configurable interval
- Edit live memory: type a new value and press Set — written immediately
- **Manual mode**: add any address (decimal or `0x` hex) with any scalar type
- **Offsetmap mode**: load an offsets.json-style file; entries are shown as
  `Group::Field` names with `effective address = base + offset`
- Process list reflows into multiple columns when the window is wide enough
- **Settings tab** (persisted between sessions): exclude root-owned/system
  processes (default on), exclude child processes of other listed processes
  (default off), and **Safe mode** which forces and locks both filters ON
- Offsetmaps are persisted between sessions (`<config>/ramona/offsetmaps`);
  every map you load is remembered, reloadable, and deletable
- Scalar value types: `u8 u16 u32 u64 i8 i16 i32 i64 f32 f64 bool`
- Daemon mode (`ramona -D`): a loopback JSON server other local software can
  drive — attach, load offsetmaps, peek/poke by name, shut down on exit
- CLI subcommands for scripting (`list`, `peek`, `poke`)
- Minimal dependencies: egui/eframe is the only crate; platform layer and
  JSON parser are hand-rolled
- x86_64 Windows and x86_64 GNU/Linux

## Build

```sh
cargo build --release
```

Requires only a stable Rust toolchain. No system libraries beyond OpenGL.

## Usage (GUI)

```sh
ramona            # launch the GUI (default)
```

1. **Processes** — refresh, pick a process, press Attach (or attach by PID).
2. **Memory** — add addresses manually, or load an offsetmap in the
   Offsetmaps tab first. Watch values live (Auto + interval slider), edit a
   value in the Edit column and press Set to write it into the target.
3. **Offsetmaps** — load a file in the offsets.json schema (see below);
   choose a module base address in the Memory tab. All loaded maps are
   stored and available next session.

### Offsetmap formats

ramona auto-detects and loads the whole offsets.imtheo.lol endpoint family:
`offsets.json`, `offsetshex.json`, `offsets.txt`, `offsets.hpp`, `offsets.cs`,
and the matching `fflags*` files, plus `types.json` type annotations. For
example, offsets.json:

```json
{
  "Source": "https://offsets.imtheo.lol",
  "Dumped At": "19:53 01/12/2026",
  "Offsets": {
    "Humanoid": { "Health": 388, "Walkspeed": 456 },
    "DataModel": { "Workspace": 360 }
  }
}
```

Top-level metadata is displayed; `Offsets` maps `Group -> Field -> offset`.
Offsets have no types in this format, so ramona defaults them to `u64`;
change the type per row in the GUI (the choice is saved with the map).
Set the module base address in the Memory tab; each row's effective address
is `base + offset`.

See [docs/offset-formats.md](docs/offset-formats.md) for every supported
endpoint, its schema, and the auto-detection rules.

## Usage (CLI)

```sh
ramona list                       # show running processes
ramona peek <pid> 0x7ffc00 f32    # read a value
ramona poke <pid> 0x7ffc00 u32 99 # write a value
```

## Usage (daemon)

`ramona -D` (or `--daemon`) runs headless and serves **loopback-only** TCP
(`127.0.0.1`, default port `48765`, override with `--port N`). Other local
software — a game overlay, a trainer, a monitoring script — launches it, uses
it as the layer between itself and the target process, and shuts it down on
exit. The protocol is newline-delimited JSON: one request object per line,
one response object per line.

```
{"cmd":"ping"}                                   -> {"ok":true,"pong":true}
{"cmd":"list_processes"}                         -> {"ok":true,"processes":[{"pid":..,"name":".."}]}
{"cmd":"attach","pid":1234} / detach             -> {"ok":true}
{"cmd":"load_map","content":"...","name":".."}   -> {"ok":true,"name":"..","entries":N}
{"cmd":"set_base","addr":"0x7ffc00000000"}       -> {"ok":true}
{"cmd":"list_offsets","filter":"health"}         -> {"ok":true,"offsets":[{"target":"Humanoid::Health",..}]}
{"cmd":"peek","target":"Humanoid::Health"}       -> {"ok":true,"value":"..","hex":"..","type":"f32","addr":N}
{"cmd":"poke","target":"Humanoid::Health","value":"100"} -> {"ok":true}
{"cmd":"shutdown"}                               -> {"ok":true} (daemon exits)
```

`target` addresses an offsetmap entry as `"Group::Field"` (effective address
= base + offset, entry's type); `"addr"` with an optional `"type"` reaches a
raw address. `load_map` accepts any supported format, auto-detected, and
persists the map like the GUI does.

## Example implementations

`examples/ramona_client.py` is a complete standard-library-only Python
client: it downloads nothing, spawns the daemon, waits for the port, talks
to it, and shuts the daemon down in a `finally`-safe context manager.

```python
from ramona_client import Ramona  # (the file defines the Ramona class)

with Ramona(binary="./ramona", port=48765) as ramona:
    ramona.attach(1234)                                  # target process pid
    ramona.load_map(open("offsets.json").read(), name="Roblox")
    ramona.set_base(0x7ffc00000000)                      # module base
    health = ramona.peek(target="Humanoid::Health")      # -> dict(value, hex, type, addr)
    print("health:", health["value"])
    ramona.poke("200", target="Humanoid::Health")        # write memory
# leaving the with-block sends shutdown and stops the daemon
```

Run the demo end-to-end with:

```sh
RAMONA_BIN=./ramona python3 examples/ramona_client.py
```

The full script (spawning the daemon, retry-connect, JSON-lines framing,
error handling) is embedded below:

<details>
<summary><code>examples/ramona_client.py</code></summary>

```python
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
```

</details>

## Platform permissions

- **Linux:** accessing another process's memory needs ptrace permission.
  With Yama enabled (`kernel.yama.ptrace_scope=1`), only child processes
  qualify. To analyse unrelated processes:
  `sudo sysctl kernel.yama.ptrace_scope=0` (session-wide), or run ramona
  with elevated rights.
- **Linux (sudo + GUI):** ramona detects when it runs as root under `sudo`
  and points `XAUTHORITY`/`XDG_RUNTIME_DIR` at the invoking user's session,
  so the GUI opens on your display instead of failing with
  "Authorization required, but no authorization protocol specified".
  (Plain `su` without `SUDO_USER` set is not covered — use `sudo`.)
- **Windows:** many targets require running ramona as administrator.

## Development

See [AGENTS.md](AGENTS.md) for project rules (minimal dependencies, direct
commits to `main`, versioning policy), architecture notes, and the release
checklist.

## License

AGPL-3.0-or-later — see [LICENSE](LICENSE).
