//! Daemon mode: ramona serves other local software as a layer between it
//! and a target process. Run with `ramona -D` (see `main.rs`); the daemon
//! binds a loopback-only TCP port and speaks newline-delimited JSON: one
//! request object per line, one response object per line.
//!
//! Commands (all take `{"cmd": "..", ..}`):
//!   ping                      -> {"ok":true,"pong":true}
//!   shutdown                  -> {"ok":true} then the daemon exits
//!   list_processes            -> {"ok":true,"processes":[{"pid","name"}]}
//!   attach {pid} / detach     -> attach to / release the target process
//!   load_map {content, name?} -> parse (auto-detected format), persist and
//!                                activate an offsetmap -> {"ok":true,"name","entries"}
//!   set_base {addr}           -> base address added to all map offsets
//!   list_offsets {filter?}    -> {"ok":true,"offsets":[{target,offset,type}]}
//!   peek {target|addr, type?} -> {"ok":true,"value","hex","type","addr"}
//!   poke {target|addr, value, fmt?}
//!                          -> write the value -> {"ok":true}; "fmt" is
//!                             "hex" (default) for raw little-endian bytes
//!                             ("16 22 4B A1") or "dec" for decimal
//!   read {addr, len}          -> {"ok":true,"hex"}: raw bytes, len <= 1 MiB
//!   write {addr, hex}         -> writes raw bytes of any length -> {"ok":true}
//!   regions                   -> {"ok":true,"regions":[{"start","end",
//!                                 "perms","name"}]} for the attached
//!                                 process; start/end are 0x-hex strings
//!                                 (JSON numbers cannot hold full 64-bit
//!                                 addresses exactly)
//!   share                     -> {"ok":true}; only with --stdio on Linux, when
//!                                stdin is a socket: sends the open memory and
//!                                maps files of the attached process over it
//!
//! `--daemon --stdio` serves the same protocol on stdin/stdout until stdin
//! closes; the polkit-elevated helper runs this way, because a root process
//! must not take requests from whoever can reach a loopback port.
//!
//! `target` addresses an entry as "Group::Field" (offset + base, entry's
//! type); `addr` is a raw address (decimal or 0x-prefixed, u64 by default
//! unless `type` is given).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

use crate::json::{self, Json};
use crate::offsetmap::OffsetMap;
use crate::platform::{self, Process};
use crate::value::{self, ValType};

pub const DEFAULT_PORT: u16 = 48765;

/// Largest `read` a client may request.
const MAX_READ: u64 = 1 << 20;

/// Binds 127.0.0.1:port and serves until a client sends `shutdown`.
pub fn run(port: u16) -> Result<(), String> {
    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("cannot bind 127.0.0.1:{port}: {e}"))?;
    eprintln!("ramona daemon listening on 127.0.0.1:{port}");
    serve(listener);
    Ok(())
}

#[derive(Default)]
struct DaemonState {
    process: Option<Process>,
    map: Option<OffsetMap>,
    base: u64,
    /// The socket to the program that started this helper. Only that program
    /// may be handed open files, never a client on the port.
    share: Option<i32>,
}

/// Serves connections sequentially until one sends `shutdown`.
pub fn serve(listener: TcpListener) {
    let mut state = DaemonState::default();
    for stream in listener.incoming().flatten() {
        // Replies are small and newline-delimited; without TCP_NODELAY the
        // second half of a split write sits in Nagle's buffer waiting for
        // the client's delayed ACK (~40 ms per request/response pair —
        // seconds for one browser page of elevated peek requests).
        let _ = stream.set_nodelay(true);
        let Ok(reader) = stream.try_clone() else {
            continue;
        };
        if !handle_connection(reader, stream, &mut state) {
            break;
        }
    }
}

/// Serves one client over a pipe pair until it closes or sends `shutdown`.
pub fn serve_pipe(reader: impl Read, writer: impl Write) {
    handle_connection(reader, writer, &mut DaemonState::default());
}

/// `--daemon --stdio`: the elevated helper's mode.
pub fn serve_stdio() {
    serve_sharing(std::io::stdin(), std::io::stdout(), 0);
}

/// Like `serve_pipe`, for a client at the other end of `socket`.
pub(crate) fn serve_sharing(reader: impl Read, writer: impl Write, socket: i32) {
    let mut state = DaemonState {
        share: Some(socket),
        ..Default::default()
    };
    handle_connection(reader, writer, &mut state);
}

/// Returns false when the connection requested shutdown.
fn handle_connection(reader: impl Read, mut stream: impl Write, state: &mut DaemonState) -> bool {
    let mut reader = BufReader::new(reader);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return true,
            Ok(_) => {}
        }
        let (reply, shutdown) = dispatch(line.trim(), state);
        let mut text = json::write(&reply);
        text.push('\n');
        if stream.write_all(text.as_bytes()).is_err() || stream.flush().is_err() {
            return true;
        }
        if shutdown {
            return false;
        }
    }
}

fn ok(extra: Vec<(&str, Json)>) -> Json {
    let mut fields: Vec<(&str, Json)> = vec![("ok", Json::Bool(true))];
    fields.extend(extra);
    json::obj(fields)
}

fn err(message: &str) -> Json {
    json::obj(vec![("ok", Json::Bool(false)), ("error", json::s(message))])
}

/// Handles one request line; returns the reply and whether shutdown was
/// requested.
fn dispatch(req: &str, state: &mut DaemonState) -> (Json, bool) {
    let root = match json::parse(req) {
        Ok(root @ Json::Obj(_)) => root,
        _ => return (err("request must be a JSON object"), false),
    };
    let cmd = root.get("cmd").and_then(Json::as_str).unwrap_or("");
    let reply = match cmd {
        "ping" => ok(vec![("pong", Json::Bool(true))]),
        "shutdown" => return (ok(vec![]), true),
        "list_processes" => match platform::list_processes() {
            Ok(procs) => ok(vec![(
                "processes",
                Json::Arr(
                    procs
                        .iter()
                        .map(|p| {
                            json::obj(vec![
                                ("pid", json::num(p.pid as u64)),
                                ("name", json::s(&p.name)),
                            ])
                        })
                        .collect(),
                ),
            )]),
            Err(e) => err(&e),
        },
        "attach" => match root.get("pid").and_then(Json::as_u64) {
            Some(pid) if pid <= u32::MAX as u64 => {
                let right = match root.get("right") {
                    None => Ok(None),
                    Some(Json::Str(s)) => value::parse_right(s).map(Some),
                    Some(n) => n
                        .as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .map(Some)
                        .ok_or_else(|| "attach: invalid \"right\"".to_string()),
                };
                match right.and_then(|r| Process::open_with(pid as u32, r)) {
                    Ok(p) => {
                        state.process = Some(p);
                        ok(vec![])
                    }
                    Err(e) => err(&e),
                }
            }
            _ => err("attach: missing \"pid\""),
        },
        "detach" => {
            state.process = None;
            ok(vec![])
        }
        "load_map" => {
            let Some(content) = root.get("content").and_then(Json::as_str) else {
                return (err("load_map: missing \"content\""), false);
            };
            match OffsetMap::detect_and_parse(content) {
                Ok(mut map) => {
                    if let Some(name) = root.get("name").and_then(Json::as_str) {
                        if !name.is_empty() {
                            map.name = name.to_string();
                        }
                    }
                    if map.name.is_empty() {
                        map.name = "daemon-map".to_string();
                    }
                    let count = map.entries.len();
                    let name = map.name.clone();
                    if let Err(e) = crate::offsetmap::save_stored(&map) {
                        eprintln!("daemon: offsetmap not persisted: {e}");
                    }
                    state.map = Some(map);
                    ok(vec![
                        ("name", json::s(&name)),
                        ("entries", json::num(count as u64)),
                    ])
                }
                Err(e) => err(&e),
            }
        }
        "set_base" => {
            let addr = match root.get("addr") {
                Some(Json::Str(s)) => value::parse_addr(s),
                Some(v) => v
                    .as_u64()
                    .ok_or_else(|| "set_base: bad \"addr\"".to_string()),
                None => Err("set_base: missing \"addr\"".to_string()),
            };
            match addr {
                Ok(a) => {
                    state.base = a;
                    ok(vec![])
                }
                Err(e) => err(&e),
            }
        }
        "list_offsets" => {
            let Some(map) = state.map.as_ref() else {
                return (err("no offsetmap loaded"), false);
            };
            let filter = root
                .get("filter")
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            let items: Vec<Json> = map
                .entries
                .iter()
                .filter(|e| {
                    filter.is_empty()
                        || format!("{}::{}", e.group, e.field)
                            .to_ascii_lowercase()
                            .contains(&filter)
                })
                .map(|e| {
                    json::obj(vec![
                        ("target", json::s(&format!("{}::{}", e.group, e.field))),
                        ("offset", json::num(e.offset)),
                        ("type", json::s(e.vtype.name())),
                    ])
                })
                .collect();
            ok(vec![("offsets", Json::Arr(items))])
        }
        "peek" => peek_poke(&root, state, false),
        "poke" => peek_poke(&root, state, true),
        "read" | "write" => match raw_access(&root, state, cmd == "write") {
            Ok(reply) => reply,
            Err(e) => err(&e),
        },
        "regions" => match state.process.as_ref() {
            Some(process) => match process.regions() {
                Ok(regions) => ok(vec![("regions", regions_json(&regions))]),
                Err(e) => err(&e),
            },
            None => err("not attached to a process"),
        },
        "share" => match (state.process.as_ref(), state.share) {
            (_, None) => err("share: only for the program that started this helper"),
            (None, _) => err("not attached to a process"),
            (Some(process), Some(socket)) => match process.share(socket) {
                Ok(()) => ok(vec![]),
                Err(e) => err(&e),
            },
        },
        _ => err("unknown command"),
    };
    (reply, false)
}

/// Regions array for replies; addresses are 0x-hex strings because JSON
/// numbers (f64) lose precision above 2^53 (kernel-space mappings).
fn regions_json(regions: &[platform::MemRegion]) -> Json {
    Json::Arr(
        regions
            .iter()
            .map(|r| {
                json::obj(vec![
                    ("start", json::s(&format!("{:#x}", r.start))),
                    ("end", json::s(&format!("{:#x}", r.end))),
                    ("perms", json::s(&r.perms)),
                    ("name", json::s(&r.name)),
                ])
            })
            .collect(),
    )
}

/// `read {addr, len}` / `write {addr, hex}`: raw bytes of any length.
fn raw_access(req: &Json, state: &DaemonState, write: bool) -> Result<Json, String> {
    let process = state.process.as_ref().ok_or("not attached to a process")?;
    let addr = value::parse_addr(
        req.get("addr")
            .and_then(Json::as_str)
            .ok_or("missing \"addr\" (0x-hex string)")?,
    )?;
    if write {
        let data = req
            .get("hex")
            .and_then(Json::as_str)
            .and_then(value::decode_hex)
            .ok_or("write: missing or bad \"hex\"")?;
        process.write(addr, &data)?;
        return Ok(ok(vec![]));
    }
    let len = req
        .get("len")
        .and_then(Json::as_u64)
        .filter(|n| *n <= MAX_READ)
        .ok_or("read: \"len\" must be at most 1048576")?;
    let mut buf = vec![0u8; len as usize];
    process.read(addr, &mut buf)?;
    Ok(ok(vec![("hex", json::s(&value::encode_hex(&buf)))]))
}

fn peek_poke(req: &Json, state: &mut DaemonState, write: bool) -> Json {
    let Some(process) = state.process.as_ref() else {
        return err("not attached to a process");
    };
    let (addr, vtype) = match resolve(req, state) {
        Ok(v) => v,
        Err(e) => return err(&e),
    };
    if write {
        let Some(text) = req.get("value").and_then(Json::as_str) else {
            return err("poke: missing \"value\"");
        };
        let fmt = match req.get("fmt").and_then(Json::as_str).unwrap_or("hex") {
            "hex" => value::ValueFmt::Hex,
            "dec" => value::ValueFmt::Dec,
            other => return err(&format!("poke: unknown \"fmt\": {other} (use hex or dec)")),
        };
        let bytes = match fmt.parse_value(vtype, text) {
            Ok(b) => b,
            Err(e) => return err(&e),
        };
        match process.write(addr, &bytes[..vtype.size()]) {
            Ok(()) => ok(vec![]),
            Err(e) => err(&e),
        }
    } else {
        let mut buf = [0u8; 8];
        match process.read(addr, &mut buf[..vtype.size()]) {
            Ok(()) => {
                let hex: String = buf[..vtype.size()]
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                ok(vec![
                    ("value", json::s(&value::format(vtype, &buf))),
                    ("hex", json::s(&hex)),
                    ("type", json::s(vtype.name())),
                    ("addr", json::num(addr)),
                ])
            }
            Err(e) => err(&e),
        }
    }
}

fn resolve(req: &Json, state: &DaemonState) -> Result<(u64, ValType), String> {
    if let Some(target) = req.get("target").and_then(Json::as_str) {
        let map = state.map.as_ref().ok_or("no offsetmap loaded")?;
        let (group, field) = target
            .split_once("::")
            .ok_or("target must be \"Group::Field\"")?;
        let entry = map
            .entries
            .iter()
            .find(|e| e.group == group && e.field == field)
            .ok_or_else(|| format!("unknown target: {target}"))?;
        Ok((state.base.wrapping_add(entry.offset), entry.vtype))
    } else if let Some(addr) = req.get("addr") {
        let addr = match addr {
            Json::Str(s) => value::parse_addr(s)?,
            v => v.as_u64().ok_or("bad \"addr\"")?,
        };
        let vtype = req
            .get("type")
            .and_then(Json::as_str)
            .and_then(ValType::from_name)
            .unwrap_or(ValType::U64);
        Ok((addr, vtype))
    } else {
        Err("need \"target\" or \"addr\"".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    fn request(stream: &mut TcpStream, req: &str) -> String {
        stream.write_all(req.as_bytes()).unwrap();
        stream.write_all(b"\n").unwrap();
        stream.flush().unwrap();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let n = stream.read(&mut chunk).unwrap();
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            if buf.ends_with(b"\n") {
                break;
            }
        }
        String::from_utf8_lossy(&buf).trim().to_string()
    }

    #[test]
    fn protocol_roundtrip() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || serve(listener));

        let mut stream: TcpStream = TcpStream::connect(("127.0.0.1", port)).unwrap();

        let reply = request(&mut stream, r#"{"cmd":"ping"}"#);
        assert!(reply.contains("\"pong\":true"));

        let bad = request(&mut stream, "not json");
        assert!(bad.contains("\"error\""));

        let procs: String = request(&mut stream, r#"{"cmd":"list_processes"}"#);
        assert!(procs.contains("\"pid\""));

        let loaded = request(
            &mut stream,
            r#"{"cmd":"load_map","name":"test map","content":"Humanoid::Health = 0x184\n"}"#,
        );
        assert!(loaded.contains("\"entries\":1"), "{loaded}");

        let offsets = request(&mut stream, r#"{"cmd":"list_offsets","filter":"health"}"#);
        assert!(offsets.contains("Humanoid::Health"), "{offsets}");

        let no_attach = request(&mut stream, r#"{"cmd":"peek","addr":0}"#);
        assert!(no_attach.contains("not attached"), "{no_attach}");

        assert!(request(&mut stream, r#"{"cmd":"shutdown"}"#).contains("\"ok\":true"));
        server.join().unwrap();
    }

    #[test]
    fn peek_poke_self_process() {
        static TARGET: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || serve(listener));

        let mut stream: TcpStream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let pid = std::process::id();
        let attach = request(&mut stream, &format!(r#"{{"cmd":"attach","pid":{pid}}}"#));
        assert!(attach.contains("\"ok\":true"), "{attach}");

        let map = request(
            &mut stream,
            &format!(
                r#"{{"cmd":"load_map","content":"Test::Flag = 0x{:x}\n"}}"#,
                &TARGET as *const _ as u64
            ),
        );
        assert!(map.contains("\"entries\":1"), "{map}");

        let poke_dec = request(
            &mut stream,
            r#"{"cmd":"poke","target":"Test::Flag","value":"255","fmt":"dec"}"#,
        );
        assert!(poke_dec.contains("\"ok\":true"), "{poke_dec}");
        assert_eq!(TARGET.load(std::sync::atomic::Ordering::Relaxed), 255);

        // Default format is hex = raw LE bytes, exactly like the peek
        // reply's "hex" field: 21436587a9cbed0f <-> 0x0fedcba987654321.
        let poke = request(
            &mut stream,
            r#"{"cmd":"poke","target":"Test::Flag","value":"21436587a9cbed0f"}"#,
        );
        assert!(poke.contains("\"ok\":true"), "{poke}");
        assert_eq!(
            TARGET.load(std::sync::atomic::Ordering::Relaxed),
            0x0fedcba987654321
        );

        let bad_fmt = request(
            &mut stream,
            r#"{"cmd":"poke","target":"Test::Flag","value":"1","fmt":"bin"}"#,
        );
        assert!(bad_fmt.contains("use hex or dec"), "{bad_fmt}");

        let peek = request(&mut stream, r#"{"cmd":"peek","target":"Test::Flag"}"#);
        assert!(peek.contains("1147797409030816545"), "{peek}");
        assert!(peek.contains("21436587a9cbed0f"), "{peek}");
        assert!(peek.contains("\"type\":\"u64\""), "{peek}");

        let unknown = request(&mut stream, r#"{"cmd":"peek","target":"Nope::Missing"}"#);
        assert!(unknown.contains("unknown target"), "{unknown}");

        let _ = request(&mut stream, r#"{"cmd":"shutdown"}"#);
        server.join().unwrap();
    }
}
