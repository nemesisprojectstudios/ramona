# ramona daemon protocol

`ramona -D` (or `--daemon`) runs headless and serves **loopback-only** TCP
on `127.0.0.1` (default port `48765`, override with `--port N`). Other
local software — a trainer, overlay, or monitoring script — launches it,
uses it as the layer between itself and the target process, and shuts it
down on exit.

Framing: newline-delimited JSON. One request object per line, one response
object per line. Every response carries an `"ok"` bool; on failure it
carries `"error"` instead of the result fields.

Request/response reference:

```
{"cmd":"ping"}
    -> {"ok":true,"pong":true}

{"cmd":"shutdown"}
    -> {"ok":true}   (the daemon exits)

{"cmd":"list_processes"}
    -> {"ok":true,"processes":[{"pid":1234,"name":"game.exe"}, ...]}

{"cmd":"attach","pid":1234}
    -> {"ok":true}
{"cmd":"detach"}
    -> {"ok":true}

{"cmd":"load_map","content":"<file contents>","name":"Roblox"}
    -> {"ok":true,"name":"Roblox","entries":N}
   `content` is any supported offsetmap format (offsets.json, hex.json,
   txt, hpp, cs — auto-detected). The map is persisted between sessions
   like the GUI does and becomes the active map.

{"cmd":"set_base","addr":"0x7ffc00000000"}
    -> {"ok":true}
   Effective address of a map entry = base + offset.

{"cmd":"list_offsets","filter":"health"}
    -> {"ok":true,"offsets":[{"target":"Humanoid::Health","offset":N,"type":"f32"}, ...]}
   `filter` is optional and matches against "Group::Field" names.

{"cmd":"peek","target":"Humanoid::Health"}
{"cmd":"peek","addr":"0x7ffc00000184","type":"f32"}
    -> {"ok":true,"value":"99.0","hex":"0000c642","type":"f32","addr":N}
   `target` resolves against the active map (base + offset, entry type);
   `addr` is a raw address (u64 by default unless `type` is given).

{"cmd":"poke","target":"Humanoid::Health","value":"100"}
{"cmd":"poke","addr":"0x7ffc00000184","type":"f32","value":"100"}
    -> {"ok":true}
```

State is per-daemon: one attached process, one active map, one base
address. Connections are handled sequentially; a client that sends
`shutdown` ends the daemon.

A complete standard-library-only Python client lives at
`examples/ramona_client.py` and is embedded in the README under
"Example implementations".
