# ramona

A RAM analyser and memory offset explorer, written in native Rust.

ramona attaches to running processes to view, monitor, and edit their exact
in-memory values in real time. Memory values can be paired with names or IDs
through user-supplied **offsetmaps**, so a raw number at offset `0x184` becomes
`Humanoid::Health`.

## Status

`v0.1.0-alpha`

## Features

- Graphical interface (egui) with tabs: **Processes**, **Memory**,
  **Offsetmaps** — uniform-sized buttons and controls throughout
- Attach to any running process and watch a live table of memory values
  with auto-refresh at a configurable interval
- Edit live memory: type a new value and press Set — written immediately
- **Manual mode**: add any address (decimal or `0x` hex) with any scalar type
- **Offsetmap mode**: load an offsets.json-style file; entries are shown as
  `Group::Field` names with `effective address = base + offset`
- Offsetmaps are persisted between sessions (`<config>/ramona/offsetmaps`);
  every map you load is remembered, reloadable, and deletable
- Scalar value types: `u8 u16 u32 u64 i8 i16 i32 i64 f32 f64 bool`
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

### Offsetmap format

ramona loads the schema used by https://offsets.imtheo.lol/offsets.json:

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

## Usage (CLI)

```sh
ramona list                       # show running processes
ramona peek <pid> 0x7ffc00 f32    # read a value
ramona poke <pid> 0x7ffc00 u32 99 # write a value
```

## Platform permissions

- **Linux:** accessing another process's memory needs ptrace permission.
  With Yama enabled (`kernel.yama.ptrace_scope=1`), only child processes
  qualify. To analyse unrelated processes:
  `sudo sysctl kernel.yama.ptrace_scope=0` (session-wide), or run ramona
  with elevated rights.
- **Windows:** many targets require running ramona as administrator.

## Development

See [AGENTS.md](AGENTS.md) for project rules (minimal dependencies, direct
commits to `main`, versioning policy), architecture notes, and the release
checklist.

## License

AGPL-3.0-or-later — see [LICENSE](LICENSE).
