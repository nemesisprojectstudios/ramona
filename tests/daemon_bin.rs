//! End-to-end smoke test: boots the real `ramona --daemon` binary, waits
//! for its "listening on" line, speaks the JSON-lines protocol over
//! loopback TCP, and shuts it down.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};

use ramona::json::{self, Json};

fn free_port() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[test]
fn daemon_ping_and_shutdown() {
    let port = free_port();
    let mut child = Command::new(env!("CARGO_BIN_EXE_ramona"))
        .args(["--daemon", "--port", &port.to_string()])
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .expect("spawn ramona --daemon");
    let stderr = child.stderr.take().expect("piped stderr");
    let mut reader = BufReader::new(stderr);
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).expect("read daemon stderr");
        assert!(n > 0, "daemon exited before listening");
        if line.contains("listening on") {
            break;
        }
    }
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    let reply = roundtrip(&mut stream, r#"{"cmd":"ping"}"#);
    assert_eq!(
        reply.get("pong"),
        Some(&Json::Bool(true)),
        "reply: {reply:?}"
    );

    let unknown = roundtrip(&mut stream, r#"{"cmd":"nope"}"#);
    assert_eq!(unknown.get("ok"), Some(&Json::Bool(false)));

    #[cfg(target_os = "linux")]
    peek_mapped_memory(&mut stream);

    roundtrip(&mut stream, r#"{"cmd":"shutdown"}"#);
    let status = child.wait().expect("wait daemon");
    assert!(status.success(), "daemon exit status: {status}");
}

/// Attaches the daemon to a *different* process (the daemon itself, found
/// through list_processes) and peeks a definitely-mapped address: the ELF
/// header of the binary's first mapping (7f 45 4c 46). Exercises the real
/// open/seek/read path across processes, not just self-reads.
#[cfg(target_os = "linux")]
fn peek_mapped_memory(stream: &mut TcpStream) {
    let procs = roundtrip(stream, r#"{"cmd":"list_processes"}"#);
    let Json::Arr(items) = procs.get("processes").expect("processes") else {
        panic!("processes is not an array");
    };
    let mut daemon_pid = None;
    for item in items {
        let name = item.get("name").and_then(Json::as_str).unwrap_or("");
        if name == "ramona" || name == "daemon_bin" {
            if let Some(pid) = item.get("pid").and_then(Json::as_u64) {
                daemon_pid = Some(pid as u32);
            }
        }
    }
    let Some(pid) = daemon_pid else {
        panic!("daemon binary not found in its own process list");
    };
    assert_eq!(
        roundtrip(stream, &format!(r#"{{"cmd":"attach","pid":{pid}}}"#)).get("ok"),
        Some(&Json::Bool(true))
    );

    let maps = std::fs::read_to_string(format!("/proc/{pid}/maps")).expect("maps");
    let first = maps.lines().next().expect("first mapping");
    let base = u64::from_str_radix(first.split('-').next().unwrap(), 16).unwrap();

    let reply = roundtrip(
        stream,
        &format!(r#"{{"cmd":"peek","addr":"{base:#x}","type":"u32"}}"#),
    );
    assert_eq!(reply.get("ok"), Some(&Json::Bool(true)), "peek: {reply:?}");
    assert_eq!(
        reply.get("hex").and_then(Json::as_str),
        Some("7f454c46"),
        "ELF magic at the binary's base"
    );

    let bad = roundtrip(stream, r#"{"cmd":"peek","addr":"0x1000","type":"u8"}"#);
    assert_eq!(bad.get("ok"), Some(&Json::Bool(false)));

    let regions = roundtrip(stream, r#"{"cmd":"regions"}"#);
    assert_eq!(
        regions.get("ok"),
        Some(&Json::Bool(true)),
        "regions: {regions:?}"
    );
    let Json::Arr(list) = regions.get("regions").expect("regions array") else {
        panic!("regions is not an array");
    };
    assert!(!list.is_empty(), "attached process has no regions");
    let first = &list[0];
    let start = first.get("start").and_then(Json::as_str).expect("start");
    let end = first.get("end").and_then(Json::as_str).expect("end");
    assert!(
        start.starts_with("0x"),
        "start must be a hex string: {start}"
    );
    assert!(end.starts_with("0x"), "end must be a hex string: {end}");

    let _ = roundtrip(stream, r#"{"cmd":"detach"}"#);
}

fn roundtrip(stream: &mut TcpStream, request: &str) -> Json {
    stream
        .write_all(request.as_bytes())
        .and_then(|_| stream.write_all(b"\n"))
        .and_then(|_| stream.flush())
        .expect("write request");
    let mut line = String::new();
    let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
    let n = reader.read_line(&mut line).expect("read reply");
    assert!(n > 0, "daemon closed the connection");
    json::parse(line.trim()).expect("valid JSON reply")
}
