# Supported offsetmap formats

ramona loads offsetmaps from the [offsets.imtheo.lol](https://offsets.imtheo.lol)
endpoint family. When a file is loaded (GUI path input or daemon `load_map`),
the format is auto-detected — see `OffsetMap::detect_and_parse` in
`src/offsetmap.rs`. All values are stored as `u64` unless a type is assigned
via the GUI or a `types.json` merge.

## Auto-detection rules

| Condition on the file              | Parsed as     |
| ---------------------------------- | ------------- |
| First non-whitespace char is `{`   | JSON variants |
| Contains `::`                      | txt           |
| Contains `namespace` or `class `   | hpp / cs      |

## Endpoints

### offsets.json — supported

Root JSON object. Metadata pairs (every top-level key except the offsets
table) are kept for display; `"Offsets"` holds `Group -> Field -> integer`:

```json
{"Source": "https://offsets.imtheo.lol", "Roblox Version": "version-...",
 "Total Offsets": 394,
 "Offsets": {"TaskScheduler": {"Pointer": 150043224}, "Humanoid": {"Health": 388}}}
```

### offsetshex.json — supported

Identical to `offsets.json`, but values are `"0x.."` hex **strings**
(`"Pointer": "0x8f17a58"`). Both numeric and string values are accepted in
any JSON variant.

### fflags.json — supported

Same schema, but the offsets table key is `"FFlagOffsets"` and the groups are
`FFlagList` and `FFlags`. Values are **absolute addresses** — use them with
base address `0` (or `fflagshex.json` hex strings):

```json
{"FFlagOffsets": {"FFlagList": {"Pointer": 141000936},
                  "FFlags": {"FFlagDebugSimDefaultPrinciples": 141045992}}}
```

### fflagshex.json — supported

`fflags.json` with `"0x.."` string values.

### offsets.txt — supported

CRLF line-delimited `Group::Field = 0x<hex>` assignments:

```
TaskScheduler::Pointer = 0x8f17a58
Humanoid::Health = 0x184
```

### fflags.txt — supported (format inferred)

The endpoint blocked automated fetching during development, so the exact
bytes were never verified. Based on the family's structure it is assumed to
be `FFlags::FlagName = 0x<hex>` lines matching the offsets.txt pattern; the
parser accepts it as-is. Report an issue if real files diverge.

### offsets.hpp — supported

C++ header. `namespace` context tracking maps each constant to its innermost
namespace; `/* */` and `//` comments are stripped; non-hex assignments (e.g.
`inline std::string ClientVersion = "..."`) are skipped:

```cpp
namespace Offsets {
namespace Humanoid {
inline constexpr uintptr_t Health = 0x184; // 0x184 0x1F0
}
}
```

### offsets.cs — supported

C# source, parsed by the same scanner (`public static class Humanoid { public
const long Health = 0x184; }` → group `Humanoid`, field `Health`).

### fflags.hpp / fflags.cs — supported

Same layout under `namespace FFlagOffsets`; the shared hpp/cs parser handles
them.

### types.json — merge support

Annotates entries with C/C++ type names: `{"Types": {"Humanoid": {"Health":
"float"}}}`. The GUI can load it as a normal offsetmap file (it fails only if
it contains no offsets, so use the daemon/store for pure type files) — the
intended use is `apply_types_json`, which merges scalar annotations into an
already-loaded map. Known names: `float`, `double`, `bool`, `int`,
`unsigned int`, `short`, `unsigned short`, `char`/`unsigned char`/`BYTE`,
`__int64`/`long`/`long long`. Composite or unknown names (`string`,
`Vector3`, `CFrame`, `unknown`, ...) keep the raw `u64` default.

### struct.hpp — not parsed

C++ struct definitions with padding fields and `sizeof` comments
(`char pad_0[0x18]; float AirDensity; // 0x18`). Reference documentation
only; offsets come from the other endpoints.

## ramona store format

Whatever the source format, loaded maps are persisted under
`<config>/ramona/offsetmaps/<slug>.json` in ramona's own schema, which adds a
value type per entry:

```json
{"name": "Roblox", "meta": {"Source": "..."},
 "entries": [{"group": "Humanoid", "field": "Health", "offset": 388, "type": "f32"}]}
```
