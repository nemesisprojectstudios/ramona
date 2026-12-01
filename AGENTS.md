# AGENTS.md — ramona

Guidance for AI coding agents and human contributors working on ramona.

## What ramona is

ramona is a RAM analyser and memory offset explorer written in native Rust.
It attaches to running processes to view, monitor, and edit their live
memory, and pairs raw memory values with names/IDs via user-supplied
**offsetmaps**. Targets: x86_64 Windows and x86_64 GNU/Linux.

## Non-negotiable project rules

- **Minimal dependencies.** `Cargo.toml` currently has zero dependencies.
  Do not add a dependency unless it is essential and approved. Platform
  APIs are hand-rolled FFI (`src/platform/windows.rs`) or procfs
  (`src/platform/linux.rs`), not `windows-sys`/`winapi`/`libc`.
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
  main.rs             CLI (list / peek / poke) — smoke-testable backend use
  lib.rs              library root
  value.rs            scalar value types: parse, format, sizes (ValType)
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

## Conventions

- Edition 2021, stable Rust only.
- Errors are `Result<_, String>` at the platform boundary; user-facing
  messages are lowercase, no panic paths on expected failures.
- Little-endian everywhere: `value::parse`/`value::format` deal in LE bytes.
- UI elements (once the GUI lands) share uniform sizing; tabs + buttons.
- Keep the memory backend UI-agnostic: the GUI consumes
  `platform::Process` and `value::ValType`, never OS APIs directly.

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
