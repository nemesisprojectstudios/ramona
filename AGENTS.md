# AGENTS.md — ramona

Guidance for AI coding agents and human contributors working on ramona.

## What ramona is

ramona is a RAM analyser and memory offset explorer written in native Rust.
It attaches to running processes to view, monitor, and edit their live
memory, and pairs raw memory values with names/IDs via user-supplied
**offsetmaps**. Targets: x86_64 Windows and x86_64 GNU/Linux.

## Non-negotiable project rules

- **Minimal dependencies.** The only dependency is `eframe` (egui) for the
  GUI. Do not add another dependency unless it is essential and approved.
  Platform APIs are hand-rolled FFI (`src/platform/windows.rs`) or procfs
  (`src/platform/linux.rs`), not `windows-sys`/`winapi`/`libc`. JSON is
  handled by the in-house minimal parser (`src/json.rs`), not serde_json.
- **Push straight to `main`.** No pull requests, no feature branches.
  Commits should be small, focused, and pass CI.
- **Versioning** (in `Cargo.toml`):
  - Current line starts at `0.4.3-alpha`. Keep `CHANGELOG.md` in sync
    with every release (add an entry before pushing the tag).
  - **Patch** (third number) bump: bug fixes and small corrections.
  - **Feature batch** (second number) bump: a new batch of features.
  - Pre-release tag (`-alpha`) stays until the project is release-stable.
- **CI green before push.** Run, at minimum:
  ```sh
  cargo fmt --check
  cargo clippy --all-targets -- -D warnings
  cargo test
  cargo check --target x86_64-pc-windows-msvc   # from a Linux dev box
  ```
- **No workflow artifacts.** CI uploads nothing; releases attach binaries
  directly to a GitHub Release (`.github/workflows/release.yml`, triggered
  by pushing a `v*` tag).

## Layout

```
src/
  main.rs             entry point: no args / `gui` launches the GUI;
                      `-D`/`--daemon` [--port N] runs the daemon;
                      `-C`/`--cli` runs the interactive `[ramona]#` console;
                      `launch <exe>` starts a child + attaches + opens the
                      console; `list` / `peek` / `poke` / `table` / `conv`
                      exercise the backend via CLI (CliState::exec drives
                      interactive commands; interactive commands also include
                      clear, launch, monitored, kill, terminate; launched
                      children are tracked in CliState and reaped on
                      monitored/kill). Short flags cluster in any order:
                      -C -D -S -r -c -V -h (long: --cli --daemon --safe-mode
                      --show-rootowned --hide-child --version --help); -S/-r/-c
                      write the matching persisted Settings values. Behind a
                      command that opens a process, -r is --right <mask> (the
                      OpenProcess access rights, Windows only). Every
                      interactive command parses trailing -h/--help (usage
                      line) and -v/--verbose (verbose errors/output); watch
                      catches SIGINT so ctrl+C stops polling without killing
                      the session. EXCEPTIONS that parse their own flags
                      (bypassing split_flags in exec, and the global arg loop
                      passes everything after them through raw): `poke` — its
                      -h/--hex selects the raw-LE value format (default) and
                      cannot mean help (help = `help poke` or --help),
                      -d/--dec selects decimal; and `conv` — -f/-s/--from/
                      --source introduce the source base (bin|dec|hex).
                      Interactive input keeps shell-style quotes literally,
                      so poke values get one matching quote pair stripped
  lib.rs              library root
  app.rs              egui application: tabs (Processes / Memory / Monitored /
                      Offsetmaps / Settings), uniform-sized controls, live
                      table, value editing, memory ranges browser (merged
                      regions + per-range popup: type dropdown re-strides the
                      listing, 128 rows/page, only the visible page is read —
                      never read a whole range), launch-and-attach (children
                      of ramona are ptrace-attachable without elevation),
                      kill/terminate with confirmation dialog; children are
                      reaped via try_wait in poll()
  daemon.rs           daemon mode: loopback-only TCP (default 48765),
                      newline-delimited JSON protocol; serve(listener) is the
                      testable core, run(port) binds + prints the listen line.
                      INVARIANT: every daemon/helper connection MUST set
                      TCP_NODELAY and every message MUST be a single
                      newline-terminated write on BOTH sides — Nagle plus a
                      split payload/newline write stalls ~40 ms per round
                      trip (delayed ACK), which froze the ranges browser on
                      elevated attaches (5.6 s per 128-row refresh)
  settings.rs         user settings (exclude privileged / children, safe
                      mode), persisted in <config>/ramona/settings.json
  value.rs            scalar value types: parse, format, sizes (ValType),
                      address parsing (decimal / 0x hex); ValueFmt selects a
                      poke value's format explicitly (Hex default / Dec, no
                      auto detection) and parse_value strips whitespace then
                      parses; parse_hex_le reads raw LE bytes ("16 22 4B A1"
                      -> bytes 16 22 4B A1, right-zero-padded to the type's
                      size, rejects odd digit counts / non-hex / 0x prefix /
                      overlong input)
  json.rs             minimal JSON parser + serializer (no serde)
  lineedit.rs         interactive line editor: raw-mode terminal input on
                      unix (termios/poll via hand-rolled extern "C", no
                      libc crate), history, cursor movement, word delete;
                      decode() is the pure, tested key decoder; falls back
                      to plain read_line when stdin is not a tty. Bytes are
                      read through the raw fd (ManuallyDrop<File> over fd 0,
                      NO std stdin buffering) — a buffered reader swallows
                      escape sequences on the first 1-byte read and breaks
                      arrow keys; do not reintroduce stdin() here
  offsetmap.rs        offsetmap parsing (auto-detect: json / hex-string json /
                      txt / hpp / cs; FFlagOffsets root key; types.json merge
                      via apply_types_json), ramona store schema, persistence
                      in <config>/ramona/offsetmaps (list/save/load/delete)
  platform/
    mod.rs            platform-neutral surface (ProcessInfo, Process
                      (open/read/write/regions), list_processes,
                      memory_regions/MemRegion, launch, kill_process,
                      process_name, merge_regions — collapses adjacent
                      same-name same-perm maps into named ranges,
                      prepare_gui_env no-op off Linux). Region listing for
                      an ATTACHED process always goes through
                      Process::regions — never platform::memory_regions,
                      which the unprivileged process may not be able to
                      service (elevated targets serve it via the helper)
    linux.rs          /proc/<pid>/mem backend (std only); ProcessInfo carries
                      ppid (/proc/<pid>/stat) and privileged (dir uid == 0);
                      Process is an enum: Local (/proc file) or Remote
                      (pkexec-elevated helper daemon); on EACCES from
                      /proc/<pid>/mem, RemoteMem::spawn launches
                      `pkexec <self> --daemon --stdio` (polkit agent dialog;
                      never through a shell), attaches over the child's
                      stdin/stdout with the daemon JSON protocol and proxies
                      read/write/regions (raw bytes, 1 MiB per request).
                      First it asks the helper to `share` its open mem and
                      maps files over the socket that is its stdin
                      (SCM_RIGHTS); then Process is Local and the helper
                      ends. The proxy is the fallback. Drop
                      closes the pipe, which ends the helper. INVARIANT: the
                      root helper never listens on a port. Agent order (authorize()):
                      the running desktop agent; on pkexec's "No
                      authentication agent found" an installed agent's
                      systemd user service is started and pkexec retried;
                      last pkttyagent, only when stdin is a tty (once per
                      session, respawned if it exited, never killed; its
                      stdio stays attached, or the prompt is invisible).
                      Never register pkttyagent first: it displaces the
                      desktop dialog. pkexec stderr is captured and quoted
                      when it exits early; deadline 2 minutes with an agent
                      hint.
                      kill_process: SIGTERM/SIGKILL via hand-rolled kill(2).
                      Helper replies are awaited for at most 5 s (a stuck
                      helper errors out instead of hanging the UI); after a
                      failed exchange the link is dropped so replies cannot
                      pair with the wrong request. Helper addresses travel as 0x-prefixed
                      hex STRINGS — JSON numbers are f64 here and lose
                      precision above 2^53 (kernel-space mappings like
                      0xffffffffff600000 would silently round). The daemon's peek reply
                      "hex" field is RAW little-endian byte pairs without a
                      0x prefix ("0000c642"); decode_hex parses hex pairs,
                      never parse_addr (which would read it as decimal and
                      corrupt every elevated read). Process::open must
                      never block the GUI thread (app.rs runs it on a
                      worker thread). read_only() reports an open without
                      write access (GUI/CLI show a read-only badge).
                      prepare_gui_env() rebuilds the desktop session
                      environment for root (sudo/pkexec) by scanning /proc
                      for a live process owning a display session and
                      copying DISPLAY, WAYLAND_DISPLAY, XDG_RUNTIME_DIR,
                      XAUTHORITY, XDG_SESSION_TYPE and
                      DBUS_SESSION_BUS_ADDRESS from its environ — this is
                      what makes `sudo ramona` open the user's display
    windows.rs        kernel32 FFI backend (hand-rolled extern "system");
                      kill_process uses OpenProcess+TerminateProcess (no
                      SIGTERM equivalent — both kill and terminate use it);
                      privileged = pid <= 4 or SYSTEM_PROCESSES name blocklist
tests/
  self_test.rs        value roundtrips + self-process read/write tests
  daemon_bin.rs       end-to-end: boots the real --daemon binary, waits for
                      the "listening on" stderr line, exercises ping /
                      unknown-command / shutdown over loopback TCP
examples/
  ramona_client.py    stdlib-only Python daemon client (context manager,
                      spawn -> retry-connect -> JSON lines -> shutdown); the
                      full text is embedded in README "Example implementations"
docs/
  offset-formats.md   every supported offsets.imtheo.lol endpoint + schemas
packaging/
  com.nemesisprojectstudios.ramona.policy  polkit policy (auth_admin_keep)
  49-ramona.rules                          optional password-free rule
.github/workflows/
  ci.yml              push to main: ubuntu (fmt+clippy+test) and windows
                      (clippy+test) in parallel, Swatinem/rust-cache, debug
                      only — release builds live in release.yml
  release.yml         on v* tags: builds --release both targets with
                      rust-cache, generates a sha256 checksum per asset
                      (sha256sum, also on Windows via git-bash), attaches
                      binaries + checksums to the Release
```

## Offsetmap formats

Input files follow the offsets.imtheo.lol endpoint family; the format is
auto-detected by `OffsetMap::detect_and_parse`:

- `offsets.json` / `fflags.json`: JSON object, metadata pairs plus an
  `"Offsets"` or `"FFlagOffsets"` root table of `Group -> Field -> integer`.
- `offsetshex.json` / `fflagshex.json`: same, values are `"0x.."` strings
  (both numeric and string values are accepted).
- `offsets.txt` / `fflags.txt`: `Group::Field = 0x<hex>` lines (fflags.txt's
  exact bytes were never fetched — the endpoint blocks bots; the txt parser
  is assumed to cover it).
- `offsets.hpp` / `offsets.cs` / `fflags.hpp` / `fflags.cs`: C++/C# sources;
  the shared hpp/cs scanner tracks `namespace`/`class` context and keeps
  `Field = 0x<hex>;` assignments only.
- `types.json`: `apply_types_json` merges scalar type annotations into a
  loaded map; composite/unknown names keep the u64 default.
- `struct.hpp`: documentation only, not parsed.

See docs/offset-formats.md for the full schemas. The source format carries
no value types; ramona assigns u64 by default and the type is editable per
entry in the GUI (offsetmaps are loaded with a module **base address**;
effective address = base + offset).

## Daemon protocol

`ramona -D` binds **127.0.0.1 only** (default port `ramona::daemon::DEFAULT_PORT`
= 48765, override `--port N`) and speaks newline-delimited JSON: one request
object per line with a `"cmd"` field, one response object per line with an
`"ok"` bool. Commands: `ping`, `shutdown` (exits the daemon),
`list_processes`, `attach{pid}` / `detach`, `load_map{content, name?}`
(auto-detects the format, persists via save_stored, activates),
`set_base{addr}`, `list_offsets{filter?}`, `peek{target|addr, type?}`,
`poke{target|addr, value, fmt?}` (fmt "hex" default = raw LE bytes,
"dec" = decimal), `regions` (memory ranges of the attached process;
start/end are 0x-hex strings because JSON numbers lose precision above
2^53). A `target` is `"Group::Field"` resolved against
base + offset with the entry's type; `addr` is a raw address (u64 unless
`type` is given). State is per-daemon (one attached process, one active map);
connections are handled sequentially. Keep the daemon GUI-independent: it
may use platform + value + offsetmap + json only. Full spec:
docs/daemon-protocol.md. An end-to-end test (tests/daemon_bin.rs) boots the
binary and exercises the protocol; keep it green.

The persisted store format is ramona's own JSON schema
(`name`, `meta`, `entries[{group, field, offset, type}]`), written under
`<config>/ramona/offsetmaps/<slug>.json` (`%APPDATA%` on Windows,
`$XDG_CONFIG_HOME` or `~/.config` on Linux).

## GUI conventions (egui 0.38)

- Four tabs: Processes / Memory / Offsetmaps / Settings. Settings persist
  via `settings::Settings` (safe mode forces both process filters ON and
  disables their checkboxes). The process list reflows into
  `column_count(available_width())` columns of pid+name+Attach cells; the
  grid id includes the column count so layout state resets on reflow.

- `eframe::App` in 0.38 implements `ui(&mut self, &mut egui::Ui, frame)`
  (drawing) and `logic(&mut self, &Context, frame)` (polling); panels are
  `egui::Panel::top/bottom(...).show(ui, ...)`, not the old
  `TopBottomPanel`.
- All buttons share fixed sizes via the `BTN` / `BTN_SMALL` / `BTN_TAB`
  constants and `ui.add_sized`; do not introduce free-form button sizing.
- The GUI never touches OS APIs; it goes through `platform::Process` and
  `value::ValType` only.
- Attaching runs on a worker thread (`App::attach` + `App::poll_attach` in
  `App::logic`): `Process::open` may block for up to two minutes inside
  polkit, and the GUI must stay responsive while it does. Never call
  `Process::open` directly from UI code.
- Memory polling happens on the UI thread via `App::logic` +
  `request_repaint_after`; entry reads are individually fault-tolerant
  (unreadable regions show "unreadable", they never panic).

## Conventions

- Edition 2021, stable Rust only.
- Errors are `Result<_, String>` at the platform boundary; user-facing
  messages are lowercase, no panic paths on expected failures.
- Little-endian everywhere: `value::parse`/`value::format` deal in LE bytes.

## Platform notes

- **Linux:** reading/writing `/proc/<pid>/mem` of another process requires
  ptrace permission. With Yama (`ptrace_scope=1`) only descendants qualify;
  users may need `sudo setcap`/`sysctl kernel.yama.ptrace_scope=0` or run
  with elevated rights. ramona must degrade gracefully with a clear error.
- **Windows:** `OpenProcess` with `PROCESS_VM_READ | PROCESS_VM_WRITE |
  PROCESS_VM_OPERATION | PROCESS_QUERY_*`; many targets require an
  elevated prompt.

## Release checklist

1. Bump version in `Cargo.toml` (and mention the change in the commit).
2. Update `README.md` if features changed.
3. `git tag vX.Y.Z[-pre] && git push origin main --tags` (tag push builds
   and attaches `ramona-x86_64-linux.tar.gz` and
   `ramona-x86_64-windows.zip` to a GitHub Release).
4. The release workflow is idempotent: a single `create-release` job owns
   release creation (deleting any release already published for the tag
   first), and build jobs only upload assets — never re-run `gh release
   create` from a matrix job, that races duplicates onto the tag. To
   re-release an existing tag, run the workflow via
   `workflow_dispatch` with the tag as input (e.g. to rebuild assets or
   repair a broken release) — do not delete and re-push tags.
