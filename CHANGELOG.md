# Changelog

All notable changes to ramona. Versioning: `vX.Y.Z-alpha` — patch (Z) bumps
for fixes and small corrections, minor (Y) bumps for new feature batches.
The `-alpha` tag stays until the project is release-stable.

## v0.4.8-alpha

### Changed

- **Linux: elevated access is as fast as direct access**: the polkit helper now
  hands its open memory and maps files over and ends, instead of passing on
  every read and write as text. If the handover fails it serves as before.
- **Linux: one system call per read or write** instead of two, and `Process`
  can be used from several threads at once.

## v0.4.7-alpha

### Added

- **Windows: choose the access rights**: `-r`/`--right <mask>` behind `peek`,
  `poke`, `table`, `regions`, `launch` and the interactive `attach` asks
  OpenProcess for exactly that mask. The daemon's `attach` takes `"right"`, the
  library has `Process::open_with`. The default stays 0x1438. In front of a
  command `-r` is still `--show-rootowned`.

### Fixed

- **Windows: `regions` was empty without the query right (0x0400)**: it now
  lists the sections of the loaded modules, or says why it cannot.

## v0.4.6-alpha

### Fixed

- **Windows: memory regions had no names**: regions inside a module now carry
  its path, as on Linux.
- **Windows: a failed attach did not say why**: the message now holds the
  system's own error.

## v0.4.5-alpha

### Fixed

- **No password dialog after a system update**: when `polkitd` restarts, a
  running desktop agent can stay up without being registered. It is now
  restarted when polkit finds no agent, instead of only started.

### Changed

- **License**: an additional permission lets all projects owned or maintained
  by Nemesis Project Studios include Ramona under any license they choose.
  Ramona itself stays AGPL-3.0-or-later.

## v0.4.4-alpha

### Fixed

- **No password dialog when started from a terminal**: the `pkttyagent`
  text prompt was registered first and took the request, so the question
  sat in the terminal behind the window. The desktop's agent is asked first.
- **No password dialog on desktops that do not start their agent** (seen
  with Hyprland): an installed `hyprpolkitagent` or `plasma-polkit-agent`
  is started through its systemd user service when polkit finds no agent.

## v0.4.3-alpha

### Security

- **The elevated helper was reachable by every local user**: it listened on
  a loopback port without authentication, so any program could read and
  write any process as root while ramona was attached. It now talks to
  ramona over a private stdin/stdout pipe (`--daemon --stdio`).
- **The helper was started through `sh -c` with broken quoting**: the
  quotes cancelled out, so a path with spaces failed and one with shell
  metacharacters ran as root. `pkexec` now gets the executable directly.

### Fixed

- **Elevated writes failed**: values were sent as `0x…` numbers while
  `poke` expects raw little-endian bytes.
- Elevated reads and writes work for any length, not only 1/2/4/8 bytes.
- A late helper reply can no longer be taken for the answer to the next
  request.

### Added

- Daemon commands `read {addr,len}` and `write {addr,hex}` for raw bytes.

## v0.4.2-alpha

### Fixed

- **Browsing memory ranges froze (then crashed) ramona on elevated
  attaches**: every peek of the browser page went over the loopback helper
  connection with Nagle's algorithm enabled, and both the helper requests
  and the daemon replies were split into two TCP writes (payload +
  newline). Nagle held each second write back until the delayed ACK
  arrived, costing ~44 ms per round trip — a 128-row browser refresh took
  5.6 s, and the auto-refresh made it permanent, appearing as a freeze
  followed by a watchdog crash. Local (non-elevated) reads were unaffected
  (51 µs each). Both sides now set `TCP_NODELAY` and send every message as
  a single newline-terminated write; the same 128-round-trip sweep now
  completes in ~7 ms. The helper connection also gained 5-second read and
  write timeouts, so a stuck helper produces an error instead of hanging
  the UI.
- **Helper peek/poke lost precision above 2^53**: addresses travelled as
  JSON numbers (f64 in ramona's in-house parser), which silently rounded
  kernel-space mappings (e.g. `0xffffffffff600000`). Addresses on the
  helper protocol are now sent as `0x`-prefixed hex strings. (The
  interactive/CLI and daemon `peek`/`poke`/`regions` APIs already used hex
  strings.)
- `regions` was undocumented and missing from the interactive help; it is
  now listed in `help` and covered in the README.

### Changed

- **Labeled peek output** — the previous bare number was ambiguous
  against `conv`'s output (interpretation issue, not a flaw: `RAW (LE)` is
  memory byte order, `conv` prints plain MSB-first numbers). `peek` now
  prints

  ```
  value (u16): 3884 (0x0f2c)
  raw (LE): 2c 0f (LSB first)
  ```

  — the `value` line's hexadecimal matches `conv -f dec 3884` digit for
  digit, and the `raw (LE)` line shows the exact memory bytes. `watch`
  gained a `ADDRESS / VALUE / RAW (LE)` header, the memory table's edit
  hint now shows the `-d`/`-h` flag forms, and `conv`'s help notes that
  its hex digits are MSB-first, not RAW (LE) byte order.

## v0.4.1-alpha

### Fixed

- **Memory ranges with elevated processes**: the ranges browser (and the
  `regions` command) read the target's mapping list as the *unprivileged*
  ramona process, so root-owned targets attached through the polkit helper
  always failed with "cannot read /proc/<pid>/maps: Permission denied".
  Region listing is now part of the platform `Process` API: local opens
  read `/proc/<pid>/maps` themselves, elevated opens ask the root-owned
  helper daemon via the new `regions` daemon command, and the Windows
  backend walks the already-held process handle.
- **Polkit authentication failed on the first try** (e.g. the pkttyagent
  terminal prompt): the terminal agent was only registered *after* the
  first `pkexec` attempt failed, but `pkexec` fails outright when no agent
  is registered at ask time. `pkttyagent` is now registered **before** the
  first elevation attempt (once per session, never killed, reaped and
  respawned if it exits), so the first prompt is answerable; on desktops
  the session's graphical agent keeps priority, so registering the
  terminal agent alongside it changes nothing for GUI users.

### Added

- **Explicit value formats for `poke`** (no auto detection): `-h`/`--hex`
  (the default) reads the value as **raw little-endian bytes** — exactly
  the byte sequence the `RAW (LE)` table columns and the daemon's `hex`
  replies show, so what you see is what you write — while `-d`/`--dec`
  reads a decimal number. Spaces inside the value are ignored
  (`16 22 4B A1` == `16224BA1`), quoted values work in interactive mode,
  and input is format-checked (hex digits / decimal digits, whole bytes,
  no value longer than the type). Applies to the top-level `ramona poke`,
  the interactive `poke`, and the daemon `poke` (new optional `"fmt"`:
  `"hex"` default / `"dec"`).
- **`conv` command** (top-level and interactive):
  `conv -f|-s|--from|--source bin|dec|hex <value>` converts an unsigned
  64-bit number between bases and prints its decimal, hexadecimal and
  binary forms.
- Daemon protocol: `regions` command (start/end as 0x-hex strings — JSON
  numbers cannot hold full 64-bit addresses).

### Changed

- Daemon `poke` values are now interpreted as raw LE hex by default (send
  `"fmt":"dec"` for the old decimal reading) — matching the CLI.

## v0.4.0-alpha

### Added

- **Memory tab redesign — memory ranges browser**: when a process is
  attached, the tab now lists the target's **named memory ranges** (the
  GUI twin of the `regions` command, with adjacent same-name mappings
  merged into one row). Previously the tab was empty until an offsetmap
  was loaded or addresses were added by hand, and the Refresh button
  appeared to do nothing. Clicking **Browse** on a range opens a popup
  window listing the addresses inside it — like the `table` command —
  with a value-type dropdown that re-strides and reinterprets the whole
  listing, prev/next page navigation (128 addresses per page), a jump-to-
  address box, live values, and an editable field per address. Only the
  visible page is read, so gigabyte ranges stay responsive.
- **Launch process and attach**: a **Launch** form on the Processes tab
  (executable path + arguments) and a `launch` CLI command (interactive
  and top-level `ramona launch <exe> [args…]`) start an executable as a
  child of ramona and attach to it. Children are ptrace-attachable
  without elevation, so no polkit round trip and no manual PID hunting.
- **Monitored tab**: lists the attached process and every process ramona
  launched (PID, name, running/exited state) with Attach, Terminate and
  Kill buttons behind a confirmation dialog, plus the launch form.
- CLI `kill <pid>` (SIGKILL) and `terminate <pid>` (SIGTERM) with a
  safe-mode guard against root-owned/system targets, a `monitored`
  listing, and a `clear` command (ANSI clear screen).
- CLI `attach` now shows the process name after the PID
  (`attached to pid 1234 (game)`), `detach` names what was detached, and
  `status` shows the name too.

### Fixed

- **Polkit text prompts were invisible**: the `pkttyagent` fallback
  registered its terminal prompt with stdout/stderr discarded, so the
  `==== AUTHENTICATING ===` banner and password prompt could never be
  seen; the agent is also now registered with a short delay *before*
  pkexec asks, closing the race where polkit answered "no authentication
  agent found" before the fallback was listening. `pkexec` stderr is
  captured and quoted verbatim when authorization ends early.

## v0.3.0-alpha

### Fixed

- **ctrl+arrow keys typed `5D` / `5C` / `5A` / `5B`** in interactive mode:
  the CSI decoder stopped at the first `;` of modified escape sequences
  (`ESC [ 1 ; 5 D`), consuming the semicolon as an ignored key and letting
  the rest leak in as literal text. The parameter list is now parsed as a
  whole, so ctrl+left / ctrl+right (and alt+left / alt+right) jump over
  whole words, and modified up/down (ctrl/alt+arrow) are consumed
  silently.
- **Duplicate releases with missing assets on a tag**: both release matrix
  jobs raced `gh release create` on the same tag and could each publish a
  separate release (observed on v0.2.4-alpha: one with windows assets only,
  one with linux assets only). Release creation now runs once in a
  dedicated `create-release` job; the build jobs only upload their assets.
  The job also deletes any release already published for the tag before
  creating, and the workflow gained a `workflow_dispatch` input so a tag
  can be re-released by hand without re-pushing it.

## v0.2.4-alpha

### Fixed

- **Arrow keys / line editing** (`ramona -C`): up/down/left/right/home/end
  produced literal `[A [B [C [D` text. Cause: std's buffered stdin
  swallowed the whole escape sequence on the first 1-byte read, so the
  poll-based escape detection never saw the continuation bytes. ramona now
  reads the terminal through the raw file descriptor (no buffering) so
  escape sequences are assembled correctly.
- **Polkit dialogs never shown**: ramona registered its pkttyagent fallback
  *before* asking polkit, which displaced the desktop's own authentication
  agent for the session, and the fallback's password prompt went to a
  hidden stderr — so no prompt of any kind appeared. Now the desktop agent
  is always tried first (its dialog shows); the pkttyagent terminal prompt
  is only registered when that fails *and* ramona is running in a terminal.
- **Garbage reads through polkit elevation**: the daemon replies with the
  `hex` field as raw little-endian byte pairs (no `0x`), but the elevated
  path parsed it as a number (decimal), silently corrupting every value
  read through the polkit helper. The payload is now decoded as hex bytes.
- Read/write errors now name the likely cause and the fix: "address not
  mapped in the target? list valid ranges with: ramona regions <pid>".

### Added

- **`regions` command** (CLI `ramona regions <pid>` and interactive
  `regions [pid]`): lists the readable/writable memory ranges of a process
  (`/proc/<pid>/maps` on Linux, VirtualQueryEx on Windows) so peek/poke/
  table targets can be picked from real, mapped addresses. Addresses
  outside these ranges are what made reads fail — the memory backend
  itself verifies correct cross-process reads in the daemon end-to-end
  test (ELF header peek).
- GUI: when every entry in the Memory tab is unreadable, the status bar
  now explains that the addresses are not mapped in the target and points
  at the module base / `ramona regions`.

## v0.2.3-alpha

### Fixed

- **Sudo GUI (Linux):** running `sudo ramona` no longer fails with
  `Failed to open connection to X server`. ramona now rebuilds the desktop
  session environment (`DISPLAY`, `WAYLAND_DISPLAY`, `XDG_RUNTIME_DIR`,
  `XAUTHORITY`, `XDG_SESSION_TYPE`, `DBUS_SESSION_BUS_ADDRESS`) by scanning
  `/proc` for a live process that owns a display session, mirroring the
  approach proven in the memrust project.
- **Polkit freeze (Linux):** an unprivileged attach to an
  elevation-gated process no longer freezes the program:
  - the GUI runs `Process::open` on a worker thread, so a polkit prompt
    blocks the attach, not the window (status bar shows the wait)
  - ramona registers a `pkttyagent` text-mode fallback agent, so `pkexec`
    can prompt even without a desktop authentication agent
  - the polkit wait is capped at 2 minutes with an actionable hint
    ("is a polkit authentication agent running?") on failure
- `table` with `-v` (interactive mode) now prints the underlying OS error
  for unreadable addresses instead of a bare `-`, so "unreadable" rows can
  be diagnosed.

### Added

- **Line editing in interactive mode** (`ramona -C`): raw-mode terminal
  input with command history (up/down), cursor movement (left/right/
  home/end), character delete, word delete (ctrl+backspace / ctrl+w /
  alt+backspace), ctrl+C and esc clear the line, ctrl+D quits, UTF-8 input.
- **Per-command `-h` / `--help` and `-v` / `--verbose`** in interactive
  mode: every command has a usage line, and `-v` enables verbose output
  (verbose errors, `[root-owned]`/ppid markers in `list`, raw bytes in
  `peek`, per-row read errors in `table`). A session-wide `verbose` toggle
  exists as well.
- **Clustered short flags** on launch, any order: `-C` (interactive),
  `-D` (daemon), `-S` (safe mode), `-r` (show root-owned), `-c` (hide
  children), `-V` (version), `-h` (help) — e.g. `-CS`, `-Crc`, `-CD`.
  Long forms `--safe-mode`, `--show-rootowned`, `--hide-child` map to the
  same persisted Settings toggles as the GUI.
- **Interactive `map` command**: load an offsetmap file (any supported
  format) inside interactive mode and target entries by `Group::Field` in
  `peek`, `poke`, `table`, and `watch`.
- **Interactive `offsets [filter]` command**: list loaded offsetmap
  entries (name, offset, type).
- **Interactive `watch` command**: poll an address or `Group::Field`
  target at a configurable interval (0.1-60 s, default 1 s) until ctrl+C
  (SIGINT is caught so the session survives).
- **Read-only badge**: both GUI and interactive mode show when a process
  was opened without write access.
- **Daemon end-to-end test** (`tests/daemon_bin.rs`): boots the real
  binary in daemon mode and exercises ping / unknown-command / shutdown
  over loopback TCP.
- **Release checksums**: releases now attach a `.sha256` per asset.
- `CHANGELOG.md` and `docs/daemon-protocol.md`.

## v0.2.2-alpha

- **polkit elevation on Linux**: run unprivileged; on ptrace permission
  denial ramona spawns a root helper of itself in daemon mode via `pkexec`
  and serves reads/writes through the loopback JSON protocol.
- `table` CLI subcommand and `table` support in interactive mode.
- Interactive CLI mode (`ramona -C`, iwctl-style `[ramona]#` prompt) with
  `list`/`attach`/`detach`/`status`/`peek`/`poke`/`table`.

## v0.2.1-alpha

- sudo GUI fix (first pass: XAUTHORITY/XDG_RUNTIME_DIR recovery from
  SUDO_USER/DOAS_USER/PKEXEC_UID).
- Process list reflows into multiple columns on wide windows.
- Settings tab: exclude root-owned/system processes, exclude child
  processes, safe mode locking both ON; persisted between sessions.

## v0.2.0-alpha

- Daemon mode (`ramona -D`, loopback JSON-lines protocol) for using ramona
  as a layer between other local software and the target process.
- Full offsets.imtheo.lol endpoint family support: offsets*/fflags* as
  `.json`, `hex.json`, `.txt`, `.hpp`, `.cs`, plus `types.json` type
  merge; `struct.hpp` documented.
- Python client example (`examples/ramona_client.py`) embedded in the
  README under "Example implementations".

## v0.1.0-alpha

- Initial feature set: `/proc`-based Linux backend, Windows kernel32 FFI
  backend, CLI (`list`/`peek`/`poke`), scalar value types, tests, CI,
  docs, GitHub Actions release pipeline (v* tags).
- egui GUI with tabs, uniform control sizing, live memory table with
  editing, offsetmap loading and persistence.
