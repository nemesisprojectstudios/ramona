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
  - Current line starts at `0.1.0-alpha`.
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
                      `list` / `peek` / `poke` exercise the backend via CLI
  lib.rs              library root
  app.rs              egui application: tabs (Processes / Memory / Offsetmaps),
                      uniform-sized controls, live table, value editing
  value.rs            scalar value types: parse, format, sizes (ValType),
                      address parsing (decimal / 0x hex)
  json.rs             minimal JSON parser + serializer (no serde)
  offsetmap.rs        offsets.json parsing, ramona store schema, persistence
                      in <config>/ramona/offsetmaps (list/save/load/delete)
  platform/
    mod.rs            platform-neutral surface (ProcessInfo, Process, list_processes)
    linux.rs          /proc/<pid>/mem backend (std only)
    windows.rs        kernel32 FFI backend (hand-rolled extern "system")
tests/
  self_test.rs        value roundtrips + self-process read/write tests
.github/workflows/
  ci.yml              fmt/clippy/test/build on ubuntu + windows, push to main
  release.yml         on v* tags: builds both targets, attaches to Release
```

## Offsetmap format

Input files follow the offsets.json schema
(https://offsets.imtheo.lol/offsets.json): a JSON object whose top-level
string/number keys are metadata and whose `"Offsets"` key holds
`Group -> Field -> integer offset`. The source format carries no value
types; ramona assigns u64 by default and the type is editable per entry in
the GUI (offsetmaps are loaded with a module **base address**; effective
address = base + offset).

The persisted store format is ramona's own JSON schema
(`name`, `meta`, `entries[{group, field, offset, type}]`), written under
`<config>/ramona/offsetmaps/<slug>.json` (`%APPDATA%` on Windows,
`$XDG_CONFIG_HOME` or `~/.config` on Linux).

## GUI conventions (egui 0.38)

- `eframe::App` in 0.38 implements `ui(&mut self, &mut egui::Ui, frame)`
  (drawing) and `logic(&mut self, &Context, frame)` (polling); panels are
  `egui::Panel::top/bottom(...).show(ui, ...)`, not the old
  `TopBottomPanel`.
- All buttons share fixed sizes via the `BTN` / `BTN_SMALL` / `BTN_TAB`
  constants and `ui.add_sized`; do not introduce free-form button sizing.
- The GUI never touches OS APIs; it goes through `platform::Process` and
  `value::ValType` only.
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
