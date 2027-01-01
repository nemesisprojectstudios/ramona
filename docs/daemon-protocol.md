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
   Windows only: an optional `right` (number or "0x.." string) is the exact
   OpenProcess access mask; the default is 0x1438.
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
   Always send addresses as 0x-prefixed hex **strings**: JSON numbers are
   f64 in ramona's parser and lose precision above 2^53 (the `"addr":N`
   echo in the reply is informational).

{"cmd":"poke","target":"Humanoid::Health","value":"42C80000"}
{"cmd":"poke","addr":"0x7ffc00000184","type":"f32","value":"100","fmt":"dec"}
    -> {"ok":true}
   The value format is explicit, never auto-detected: the default
   `"fmt":"hex"` reads `value` as **raw little-endian bytes** — exactly
   the byte sequence of peek's `"hex"` reply (`"42C80000"`); `"dec"
   reads a decimal number. Spaces inside `value` are ignored.

{"cmd":"read","addr":"0x7ffc00000184","len":24}
    -> {"ok":true,"hex":"0000c642..."}
{"cmd":"write","addr":"0x7ffc00000184","hex":"0000c642"}
    -> {"ok":true}
   Raw bytes in memory order, any length (`read`: at most 1048576).

{"cmd":"regions"}
    -> {"ok":true,"regions":[{"start":"0x562f85226000","end":"0x562f85228000",
        "perms":"r--p","name":"/usr/bin/sleep"}, ...]}
   Memory ranges of the attached process. `start`/`end` are 0x-prefixed
   hex **strings** because JSON numbers (f64) cannot hold full 64-bit
   addresses exactly; parse them like any other ramona address.
```

`ramona --daemon --stdio` serves one client with the same protocol on
stdin/stdout and exits when stdin closes. The polkit-elevated helper runs
this way: a root process must not accept requests from a loopback port that
any local user can connect to. There, and only there, `{"cmd":"share"}` sends
the attached process's open memory and maps files over stdin, which then has to
be a socket (SCM_RIGHTS). ramona uses them directly and ends the helper: every
access is then as fast as without elevation. Programs that use ramona as a library must
route these two options to `daemon::serve_stdio()`.

State is per-daemon: one attached process, one active map, one base
address. Connections are handled sequentially; a client that sends
`shutdown` ends the daemon.

Transport note: the daemon sets `TCP_NODELAY` on every connection and
writes each reply as a single newline-terminated write. Clients should do
the same (one `send`/`write` per request) — Nagle's algorithm combined
with a split payload/newline write stalls ~40 ms per round trip on Linux.

A complete standard-library-only Python client lives at
`examples/ramona_client.py` and is embedded in the README under
"Example implementations".
