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

    roundtrip(&mut stream, r#"{"cmd":"shutdown"}"#);
    let status = child.wait().expect("wait daemon");
    assert!(status.success(), "daemon exit status: {status}");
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
