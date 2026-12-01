# ramona

A RAM analyser and memory offset explorer, written in native Rust.

ramona attaches to running processes to view, monitor, and edit their exact
in-memory values in real time. Memory values can be paired with names or IDs
through user-supplied **offsetmaps**, so a raw number at `0x10C` becomes
`player_health`.

## Status

`v0.1.0-alpha` — backend and CLI are functional; the graphical interface is
under active development.

## Features (current)

- List running processes (`ramona list`)
- Read live memory of any attachable process (`ramona peek`)
- Write live memory of any attachable process (`ramona poke`)
- Scalar value types: `u8 u16 u32 u64 i8 i16 i32 i64 f32 f64 bool`,
  with decimal and `0x` hexadecimal input
- Zero runtime dependencies; hand-rolled platform layer
- x86_64 Windows and x86_64 GNU/Linux

## Build

```sh
cargo build --release
```

Requires only a stable Rust toolchain (1.75+). No system libraries.

## Usage (CLI)

```sh
ramona list                       # show running processes
ramona peek <pid> 0x7ffc00 f32    # read a value
ramona poke <pid> 0x7ffc00 u32 99 # write a value
```

Addresses accept decimal or `0x`-prefixed hexadecimal.

## Platform permissions

- **Linux:** accessing another process's memory needs ptrace permission.
  With Yama enabled (`kernel.yama.ptrace_scope=1`), only child processes
  qualify. To analyse unrelated processes:
  `sudo sysctl kernel.yama.ptrace_scope=0` (session-wide), or run ramona
  with elevated rights.
- **Windows:** many targets require running ramona as administrator.

## Offsetmaps

Offsetmaps map names/IDs to memory offsets and value types. They are
user-loadable, shareable files; ramona persists the list of known offsetmaps
between sessions. (File format is being finalised — see AGENTS.md for
project conventions.)

## Development

See [AGENTS.md](AGENTS.md) for project rules (minimal dependencies, direct
commits to `main`, versioning policy) and architecture notes.

## License

AGPL-3.0-or-later — see [LICENSE](LICENSE).
