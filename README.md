# ramona

A RAM analyser and memory offset explorer, written in native Rust.

ramona attaches to running processes to view, monitor, and edit their exact
in-memory values in real time. Memory values can be paired with names or IDs
through user-supplied **offsetmaps**, so a raw number at offset `0x184` becomes
`Humanoid::Health`.

## Status

`v0.4.3-alpha`

## Features

- Graphical interface (egui) with tabs: **Processes**, **Memory**,
  **Monitored**, **Offsetmaps** — uniform-sized buttons and controls
  throughout
- Attach to any running process and watch a live table of memory values
  with auto-refresh at a configurable interval
- **Memory ranges browser**: the Memory tab lists the target's named
  memory ranges (like the `regions` command); click **Browse** to open a
  popup listing the addresses inside a range — pick a value type from the
  dropdown to re-stride and reinterpret the listing, jump to any address,
  and edit every value in place
- Edit live memory: type a new value and press Set — written immediately
- **Manual mode**: add any address (decimal or `0x` hex) with any scalar type
- **Offsetmap mode**: load an offsets.json-style file; entries are shown as
  `Group::Field` names with `effective address = base + offset`
- **Launch process and attach**: start an executable under ramona (GUI
  button on the Processes tab, `launch` in the CLI). Launched processes
  are children of ramona, so attaching needs no polkit elevation — the
  whole monitor setup (start, permissions, PID hunt) collapses to one
  action
- **Monitored tab** (`kill`/`terminate` in the CLI): everything ramona
  owns or is attached to in one list, with Attach, Terminate (SIGTERM /
  TerminateProcess) and Kill (SIGKILL) actions behind a confirmation
  dialog; safe mode blocks signaling root-owned/system processes
- Process list reflows into multiple columns when the window is wide enough
- **Settings tab** (persisted between sessions): exclude root-owned/system
  processes (default on), exclude child processes of other listed processes
  (default off), and **Safe mode** which forces and locks both filters ON
- Offsetmaps are persisted between sessions (`<config>/ramona/offsetmaps`);
  every map you load is remembered, reloadable, and deletable
- Scalar value types: `u8 u16 u32 u64 i8 i16 i32 i64 f32 f64 bool`
- Daemon mode (`ramona -D`): a loopback JSON server other local software can
  drive — attach, load offsetmaps, peek/poke by name, shut down on exit
- **polkit elevation on Linux**: run as your normal user; when a process
  needs ptrace rights, ramona asks your polkit agent once and serves memory
  access through a short-lived elevated helper — no `sudo` required. The
  elevation prompt never freezes the GUI (it runs on a worker thread) and
  a `pkttyagent` fallback prompts on the terminal when no desktop agent is
  running; running under `sudo` works too — ramona rebuilds the desktop
  session environment so the GUI opens on the user's display
- CLI subcommands for scripting (`list`, `peek`, `poke`, `table`) and an
  interactive console (`ramona -C`, iwctl-style `[ramona]#` prompt) with
  full line editing: command history (up/down), cursor movement
  (left/right/home/end), word jump (ctrl/alt+left/right), word delete
  (ctrl+backspace / ctrl+w), ctrl+C clears the line — every command takes
  `-h` for usage and `-v` for verbose output; launch flags combine in any
  order (`-CS`, `-Crc`)
- Interactive offsetmap workflow: `map <file>` loads and persists a map,
  `offsets [filter]` lists its entries, and `peek`/`poke`/`table`/`watch`
  accept `Group::Field` targets; `watch` polls an address until ctrl+C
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

1. **Processes** — refresh, pick a process, press Attach (or attach by
   PID), or type an executable path and press **Launch** to start it under
   ramona and attach immediately.
2. **Memory** — browse the target's named memory ranges; **Browse** opens
   a range popup with a type dropdown, page navigation, an address jump
   box, and an editable value per address. Add addresses manually or load
   an offsetmap (Offsetmaps tab) for a named entries table. Watch values
   live (Auto + interval slider); Rescan refreshes the range list.
3. **Monitored** — the attached process and every process ramona launched,
   with Attach / Terminate / Kill buttons and a launch form.
4. **Offsetmaps** — load a file in the offsets.json schema (see below);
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
ramona list                                # show running processes
ramona regions <pid>                       # valid readable ranges (use these!)
ramona peek <pid> 0x7ffc00 f32             # read a value
ramona poke <pid> 0x7ffc00 u32 630000      # write raw LE bytes (hex, default)
ramona poke <pid> 0x7ffc00 u32 -d 99       # write a decimal value
ramona conv -f dec 99                      # -> decimal / hexadecimal / binary
ramona table <pid> 0x7ffc00 f32 8 4        # live table: 8 rows, stride 4
ramona launch ./game --server              # launch under ramona + attach
ramona -C                                  # interactive mode
ramona -CS                                 # interactive + safe mode lock

`peek`/`poke`/`table` need addresses that are **actually mapped** in the
target — an unmapped address reads as `unreadable`, it is not a ramona
failure. Use `ramona regions <pid>` to list every readable range with its
permissions and backing file, and pick addresses from there.
```

`table` prints `count` rows of live values starting at `addr` (default
stride = the type's size) with the raw little-endian bytes — the CLI twin
of the GUI's editable memory table; edit any row with `poke`.

Launch options combine in any order: `-C` interactive, `-D` daemon,
`-S` safe mode, `-r` show root-owned, `-c` hide children, `-V` version,
`-h` help (long forms: `--safe-mode`, `--show-rootowned`, `--hide-child`;
the three toggle the same persisted settings as the GUI).

On Windows, `-r <mask>` (`--right`) **behind** `peek`, `poke`, `table`,
`regions` or `launch` asks `OpenProcess` for exactly these access rights, as
in `ramona peek <pid> 0x7ffc00 f32 -r 0x10`. The default is `0x1438`. For
`launch` it goes before the program; in interactive mode `attach`, `regions`
and `launch` take it. Reading needs `0x10`, writing `0x28`. Without `0x400`
`regions` can only list the sections of loaded modules, not the heap.

Interactive mode shows an iwctl-style prompt with command history and line
editing:

```
[ramona]# attach 1234
[ramona]# map offsets.json                # load + persist an offsetmap
[ramona]# offsets health                  # list matching entries
[ramona]# peek Humanoid::Health -v        # by Group::Field, verbose
[ramona]# table Humanoid::Position 8 -v
[ramona]# poke Humanoid::Health 42C80000   # hex = raw LE bytes (default)
[ramona]# poke Humanoid::Health -d 100     # decimal instead
[ramona]# conv -f dec 100                  # -> decimal/hexadecimal/binary
[ramona]# watch Humanoid::Health 0.5      # poll until ctrl+C
[ramona]# launch ./game --server          # child of ramona, auto-attached
[ramona]# monitored                       # attached + launched processes
[ramona]# terminate 12345                 # SIGTERM (kill = SIGKILL)
[ramona]# clear                           # clear the terminal
[ramona]# detach
[ramona]# quit
```

`attach` reports the process name after the PID and `detach` names what
was detached. `launch <exe> [args…]` starts an executable as a child of
ramona and attaches to it — children are attachable without polkit
elevation — and the top-level `ramona launch <exe> [args…]` does the same
before opening the console. `monitored` lists everything ramona owns or is
attached to.

Commands: `list`, `attach <pid>`, `detach`, `status`, `peek`, `poke`,
`table`, `regions`, `map`, `offsets`, `watch`, `launch`, `monitored`,
`kill <pid>`, `terminate <pid>`, `clear`, `conv`, `verbose`,
`help [command]`, `quit`.

`poke` values have no auto-detected format: `-h`/`--hex` (the default)
reads the value as **raw little-endian bytes** — exactly the byte sequence
the `RAW (LE)` columns and the daemon's `hex` replies show — while
`-d`/`--dec` reads a decimal number. Spaces inside the value are ignored
(`16 22 4B A1` and `16224BA1` are the same value). `conv -f|--from|-s|
--source bin|dec|hex <value>` converts a number between the three bases.
`conv`'s hexadecimal is the plain MSB-first number — the same digits as the
`value (type): N (0x..)` label `peek` prints — which is the reverse byte
order of the `raw (LE): .. (LSB first)` line beneath it (peek shows both so
the two views can be compared directly). Every command accepts `-h` (usage) and `-v` (verbose output, including
verbose errors as the command runs; `table -v` shows the underlying
error for unreadable addresses). Editing keys: up/down cycle history,
left/right/home/end move the cursor, ctrl+left / ctrl+right (or
alt+left / alt+right) jump over whole words, backspace deletes a character,
ctrl+backspace or ctrl+w deletes a word, ctrl+C or esc clears the line,
ctrl+D quits.

## Elevation (Linux, polkit)

Run ramona as your normal user — no `sudo` needed for the GUI or CLI. When a
process refuses access (e.g. Yama ptrace_scope, root-owned targets), ramona
asks your desktop's **polkit agent** and spawns a short-lived elevated
helper: a root instance of itself in daemon mode (`--daemon --stdio`). All
reads and writes are served through that helper over a private pipe, so no
other local user or program can reach it; ramona itself never gains
root, so the display/session problems of running GUIs under `sudo`
disappear. The helper is shut down when you detach or exit.

Elevation prompts never block the interface: the GUI performs the attach
on a worker thread (the status bar shows the wait). When no desktop
authentication agent is running, ramona starts an installed one
(`hyprpolkitagent` or `plasma-polkit-agent`, through its systemd user
service). Failing that, and when ramona runs in a terminal, it registers a
`pkttyagent` agent and the prompt appears there (its prompt output stays
attached to the terminal — the `==== AUTHENTICATING ===` banner and
password prompt must be visible for it to be usable). The wait is
capped at 2 minutes, and if `pkexec` exits early its own error message
(e.g. "no authentication agent found", "not authorized") is shown
verbatim. Prefer launching your monitoring target with `launch` — child
processes need no elevation at all.

Authorization behavior: polkit's `auth_admin_keep` caches the grant per
session, so repeated attaches usually do not re-prompt. For fully
password-free elevation, install the optional rule from `packaging/`:

```sh
sudo cp packaging/49-ramona.rules /etc/polkit-1/rules.d/   # wheel/sudo users: no prompt
```

Running under `sudo` still works: ramona rebuilds the invoking user's
desktop session environment (`DISPLAY`, `WAYLAND_DISPLAY`,
`XDG_RUNTIME_DIR`, `XAUTHORITY`, `XDG_SESSION_TYPE`,
`DBUS_SESSION_BUS_ADDRESS`) by scanning `/proc` for a live process that
owns a display session, so the GUI opens on the user's screen instead of
failing with "Failed to open connection to X server". polkit elevation
remains the recommended path.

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
                             ("right":"0x38" sets the OpenProcess access
                              rights on Windows; default 0x1438)
{"cmd":"load_map","content":"...","name":".."}   -> {"ok":true,"name":"..","entries":N}
{"cmd":"set_base","addr":"0x7ffc00000000"}       -> {"ok":true}
{"cmd":"list_offsets","filter":"health"}         -> {"ok":true,"offsets":[{"target":"Humanoid::Health",..}]}
{"cmd":"peek","target":"Humanoid::Health"}       -> {"ok":true,"value":"..","hex":"..","type":"f32","addr":N}
{"cmd":"poke","target":"Humanoid::Health","value":"42C80000"} -> {"ok":true}
                             ("fmt":"dec" switches the value to decimal;
                              default "hex" = raw LE bytes)
{"cmd":"regions"}                                -> {"ok":true,"regions":[{"start":"0x..","end":"0x..","perms":"rw-","name":".."}]}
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
    ramona.poke("42C80000", target="Humanoid::Health")   # raw LE hex (default)
    ramona.poke("100", target="Humanoid::Health", fmt="dec")  # decimal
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

    def poke(self, value, target=None, addr=None, fmt=None):
        """value is raw LE hex by default ("42C80000"); fmt="dec" for decimal."""
        req = {"cmd": "poke", "value": value}
        if fmt:
            req["fmt"] = fmt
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
        #   ramona.poke("42C80000", target="Humanoid::Health")       # raw LE hex
        #   ramona.poke("100", target="Humanoid::Health", fmt="dec") # decimal
    print("daemon shut down cleanly")


if __name__ == "__main__":
    sys.exit(main())
```

</details>

## Platform permissions

- **Linux:** accessing another process's memory needs ptrace permission.
  With Yama enabled (`kernel.yama.ptrace_scope=1`), only child processes
  qualify. To analyse unrelated processes use the polkit elevation above,
  or adjust `kernel.yama.ptrace_scope`.
- **Windows:** many targets require running ramona as administrator.

## Development

See [AGENTS.md](AGENTS.md) for project rules (minimal dependencies, direct
commits to `main`, versioning policy), architecture notes, and the release
checklist. Version history lives in [CHANGELOG.md](CHANGELOG.md); the
JSON-lines daemon protocol is specified in
[docs/daemon-protocol.md](docs/daemon-protocol.md).

## License

AGPL-3.0-or-later, with an additional permission: projects owned or maintained
by Nemesis Project Studios may include Ramona under any license they choose.
Ramona's own code stays under the AGPL. See the end of [LICENSE](LICENSE).
