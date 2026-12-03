//! Linux backend: `/proc/<pid>/mem` via the standard library only.
//!
//! When a process cannot be opened because of ptrace permissions, ramona
//! elevates through polkit: it spawns a second, root-owned instance of
//! itself in daemon mode via `pkexec` (this triggers the desktop's polkit
//! agent dialog) and serves reads/writes through it, so the GUI/CLI stays
//! unprivileged and no `sudo` is needed.

use std::cell::RefCell;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::MetadataExt;
use std::process::{Child, Command, Stdio};

use super::{MemRegion, ProcessInfo};

enum Backend {
    Local { mem: File },
    Remote(RemoteMem),
}

pub struct Process {
    pid: u32,
    read_only: bool,
    backend: Backend,
}

impl Process {
    /// Opens the target's memory. Prefers read+write; falls back to
    /// read-only; on permission failure elevates via polkit (see module
    /// docs). The polkit agent dialog blocks until the user answers.
    pub fn open(pid: u32) -> Result<Process, String> {
        let path = format!("/proc/{pid}/mem");
        let local_err = match File::options().read(true).write(true).open(&path) {
            Ok(f) => {
                return Ok(Process {
                    pid,
                    read_only: false,
                    backend: Backend::Local { mem: f },
                })
            }
            Err(e) => e,
        };
        match File::open(&path) {
            Ok(f) => Ok(Process {
                pid,
                read_only: true,
                backend: Backend::Local { mem: f },
            }),
            Err(read_err)
                if read_err.kind() == std::io::ErrorKind::PermissionDenied
                    && local_err.kind() == std::io::ErrorKind::PermissionDenied =>
            {
                match RemoteMem::spawn(pid) {
                    Ok(remote) => Ok(Process {
                        pid,
                        read_only: false,
                        backend: Backend::Remote(remote),
                    }),
                    Err(elev_err) => Err(format!(
                        "cannot open memory of pid {pid}: {local_err} (ptrace permission denied; \
                         polkit elevation also failed: {elev_err})"
                    )),
                }
            }
            Err(_) => Err(format!(
                "cannot open memory of pid {pid}: {local_err} (check ptrace permissions, \
                 e.g. /proc/sys/kernel/yama/ptrace_scope)"
            )),
        }
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// True when the process was opened read-only (writes will fail).
    pub fn read_only(&self) -> bool {
        self.read_only
    }

    pub fn read(&self, addr: u64, buf: &mut [u8]) -> Result<(), String> {
        match &self.backend {
            Backend::Local { mem, .. } => {
                let mut mem = mem;
                mem.seek(SeekFrom::Start(addr))
                    .map_err(|e| format!("seek {addr:#x}: {e}"))?;
                mem.read_exact(buf).map_err(|e| {
                    format!(
                        "read {addr:#x}: {e} (address not mapped in the target? \
                         list valid ranges with: ramona regions {})",
                        self.pid
                    )
                })
            }
            Backend::Remote(remote) => remote.read(addr, buf),
        }
    }

    pub fn write(&self, addr: u64, data: &[u8]) -> Result<(), String> {
        match &self.backend {
            Backend::Local { mem, .. } => {
                let mut mem = mem;
                mem.seek(SeekFrom::Start(addr))
                    .map_err(|e| format!("seek {addr:#x}: {e}"))?;
                mem.write_all(data).map_err(|e| {
                    format!(
                        "write {addr:#x}: {e} (region not writable, opened read-only, \
                         or not mapped? see: ramona regions {})",
                        self.pid
                    )
                })
            }
            Backend::Remote(remote) => remote.write(addr, data),
        }
    }
}

/// A root-owned ramona daemon (spawned via pkexec) serving this process's
/// memory over the loopback JSON protocol.
struct RemoteMem {
    child: RefCell<Child>,
    agent: RefCell<Option<Child>>,
    stream: RefCell<BufReader<std::net::TcpStream>>,
}

impl RemoteMem {
    fn spawn(pid: u32) -> Result<RemoteMem, String> {
        let port = free_port()?;
        let exe = std::env::current_exe()
            .map_err(|e| format!("cannot locate own binary: {e}"))?
            .to_string_lossy()
            .to_string();
        eprintln!(
            "ramona: waiting for polkit authorization for pid {pid} — \
             a dialog or terminal prompt should appear (up to 2 minutes)…"
        );
        // Phase 1: plain pkexec — the desktop's polkit agent (if any) shows
        // its dialog. Only if that fails and stdin is a terminal do we
        // register a pkttyagent fallback (phase 2): spawning it
        // unconditionally would replace the session's desktop agent, and its
        // password prompt would go to a hidden stderr.
        let mut agent = None;
        let result = match pkexec_daemon(&exe, port) {
            Ok(ok) => Ok(ok),
            Err(e1) => {
                if !stdin_is_tty() {
                    Err(format!(
                        "{e1}. Hint: no desktop polkit agent answered. Install your \
                         desktop's authentication agent (polkit-gnome, polkit-kde-agent, \
                         lxpolkit, …) or run ramona from a terminal, where a terminal \
                         prompt can be used."
                    ))
                } else {
                    eprintln!(
                        "ramona: no polkit dialog appeared — retrying with a \
                         terminal prompt (pkttyagent)…"
                    );
                    agent = spawn_tty_agent();
                    // The agent must be registered with the polkit authority
                    // before pkexec asks; otherwise polkit answers "no
                    // authentication agent" before the prompt exists.
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    pkexec_daemon(&exe, port)
                }
            }
        };
        match result {
            Ok((child, stream)) => {
                let remote = RemoteMem {
                    child: RefCell::new(child),
                    agent: RefCell::new(agent),
                    stream: RefCell::new(BufReader::new(stream)),
                };
                remote
                    .call(&format!("{{\"cmd\":\"attach\",\"pid\":{pid}}}"))
                    .map_err(|e| format!("elevated helper refused pid {pid}: {e}"))?;
                Ok(remote)
            }
            Err(e) => {
                if let Some(mut a) = agent {
                    let _ = a.kill();
                    let _ = a.wait();
                }
                Err(e)
            }
        }
    }

    /// Sends one request line and reads one reply line (JSON object).
    fn call(&self, req: &str) -> Result<String, String> {
        let mut stream = self.stream.borrow_mut();
        stream
            .get_mut()
            .write_all(req.as_bytes())
            .and_then(|_| stream.get_mut().write_all(b"\n"))
            .and_then(|_| stream.get_mut().flush())
            .map_err(|e| format!("helper connection lost: {e}"))?;
        let mut line = String::new();
        stream
            .read_line(&mut line)
            .map_err(|e| format!("helper connection lost: {e}"))?;
        if line.is_empty() {
            return Err("helper closed the connection".to_string());
        }
        Ok(line)
    }

    fn read(&self, addr: u64, buf: &mut [u8]) -> Result<(), String> {
        let t = size_type(buf.len())?;
        let line = self.call(&format!(
            "{{\"cmd\":\"peek\",\"addr\":{addr},\"type\":\"{t}\"}}"
        ))?;
        let reply = crate::json::parse(line.trim()).map_err(|e| format!("helper: {e}"))?;
        let hex = reply
            .get("hex")
            .and_then(crate::json::Json::as_str)
            .ok_or_else(|| {
                reply
                    .get("error")
                    .and_then(crate::json::Json::as_str)
                    .unwrap_or("helper returned no data")
                    .to_string()
            })?;
        decode_hex(hex, buf)
    }

    fn write(&self, addr: u64, data: &[u8]) -> Result<(), String> {
        let t = size_type(data.len())?;
        let line = self.call(&format!(
            "{{\"cmd\":\"poke\",\"addr\":{addr},\"type\":\"{t}\",\"value\":\"{}\"}}",
            encode_hex(data)
        ))?;
        let reply = crate::json::parse(line.trim()).map_err(|e| format!("helper: {e}"))?;
        if reply.get("ok") == Some(&crate::json::Json::Bool(true)) {
            Ok(())
        } else {
            Err(reply
                .get("error")
                .and_then(crate::json::Json::as_str)
                .unwrap_or("helper write failed")
                .to_string())
        }
    }
}

impl Drop for RemoteMem {
    fn drop(&mut self) {
        if let Ok(mut stream) = self.stream.try_borrow_mut() {
            let req = "{\"cmd\":\"shutdown\"}\n";
            let _ = stream.get_mut().write_all(req.as_bytes());
            let _ = stream.get_mut().flush();
        }
        if let Ok(mut child) = self.child.try_borrow_mut() {
            let _ = child.wait();
        }
        if let Ok(mut agent) = self.agent.try_borrow_mut() {
            if let Some(mut a) = agent.take() {
                let _ = a.kill();
                let _ = a.wait();
            }
        }
    }
}

/// Best-effort fallback agent: pkttyagent registers a text-mode polkit
/// agent on this process so pkexec can prompt on the terminal when no
/// desktop authentication agent is running. Its stdio stays attached so
/// the "==== AUTHENTICATING ===" prompt is actually visible. Failures
/// are ignored.
fn spawn_tty_agent() -> Option<Child> {
    Command::new("pkttyagent")
        .arg("--process")
        .arg(std::process::id().to_string())
        .spawn()
        .ok()
}

/// One pkexec attempt: starts the elevated daemon and returns its child
/// handle plus a connected stream once it is listening. Fails when pkexec
/// exits first or the 2 minute polkit-dialog deadline passes.
fn pkexec_daemon(exe: &str, port: u16) -> Result<(Child, std::net::TcpStream), String> {
    let mut child = Command::new("pkexec")
        .arg("sh")
        .arg("-c")
        .arg(format!(
            "exec '{}' --daemon --port {port}",
            shell_quote(exe)
        ))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            format!(
                "cannot run pkexec: {e} (is polkit installed? an authentication \
                 agent such as polkit-gnome, polkit-kde-agent or lxpolkit \
                 must be running in your desktop session)"
            )
        })?;
    let stderr = child.stderr.take();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    loop {
        if let Some(status) = child.try_wait().ok().flatten() {
            let why = stderr
                .and_then(|mut s| {
                    let mut buf = String::new();
                    std::io::Read::read_to_string(&mut s, &mut buf).ok()?;
                    Some(buf.trim().to_string())
                })
                .filter(|s| !s.is_empty())
                .map(|s| format!(": {s}"))
                .unwrap_or_default();
            return Err(format!(
                "polkit authorization ended early (exit status: {status}){why}. \
                 Hint: an authentication agent must be running \
                 (polkit-gnome, polkit-kde-agent, lxpolkit, …); from a \
                 terminal ramona can prompt there instead."
            ));
        }
        match std::net::TcpStream::connect(("127.0.0.1", port)) {
            Ok(stream) => return Ok((child, stream)),
            Err(_) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(
                    "timed out waiting for the polkit authorization (2 minutes). \
                     Hint: is a polkit authentication agent running in your \
                     desktop session?"
                        .to_string(),
                );
            }
        }
    }
}

fn stdin_is_tty() -> bool {
    extern "C" {
        fn isatty(fd: i32) -> i32;
    }
    unsafe { isatty(0) == 1 }
}

fn free_port() -> Result<u16, String> {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .map(|l| l.local_addr().map(|a| a.port()).map_err(|e| e.to_string()))
        .map_err(|e| format!("no free port: {e}"))?
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn size_type(size: usize) -> Result<&'static str, String> {
    match size {
        1 => Ok("u8"),
        2 => Ok("u16"),
        4 => Ok("u32"),
        8 => Ok("u64"),
        _ => Err(format!("unsupported access size {size}")),
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    let value: u64 = bytes
        .iter()
        .rev()
        .fold(0u64, |acc, &b| (acc << 8) | b as u64);
    format!("0x{value:x}")
}

/// Decodes the daemon's `hex` reply: raw little-endian bytes as plain hex
/// pairs (e.g. bytes 00 00 c6 42 -> "0000c642"). Not an address — parsing
/// it with parse_addr would silently misread it as decimal.
fn decode_hex(hex: &str, buf: &mut [u8]) -> Result<(), String> {
    if hex.len() != buf.len() * 2 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("bad hex payload from helper: {hex:?}"));
    }
    for (i, byte) in buf.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16)
            .map_err(|e| format!("bad hex payload from helper: {e}"))?;
    }
    Ok(())
}

/// Readable/writable memory ranges of a process, from /proc/<pid>/maps.
pub fn memory_regions(pid: u32) -> Result<Vec<MemRegion>, String> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/maps")).map_err(|e| {
        format!("cannot read /proc/{pid}/maps: {e} (process gone or no permission)")
    })?;
    Ok(parse_maps(&text))
}

/// Parses /proc/<pid>/maps content: lines of
/// `start-end perms offset dev inode pathname`.
fn parse_maps(text: &str) -> Vec<MemRegion> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let range = fields.next()?;
            let perms = fields.next()?.to_string();
            let (start, end) = range.split_once('-')?;
            let start = u64::from_str_radix(start, 16).ok()?;
            let end = u64::from_str_radix(end, 16).ok()?;
            let name = fields.skip(3).collect::<Vec<_>>().join(" ");
            Some(MemRegion {
                start,
                end,
                perms,
                name: if name.is_empty() {
                    "[anon]".to_string()
                } else {
                    name
                },
            })
        })
        .collect()
}

/// Launches a child process with inherited stdio; returns the handle so
/// the caller can track and reap it.
pub fn launch(path: &str, args: &[String]) -> Result<Child, String> {
    Command::new(path)
        .args(args)
        .spawn()
        .map_err(|e| format!("cannot launch {path}: {e}"))
}

/// Ends a process: SIGTERM when graceful, SIGKILL otherwise.
pub fn kill_process(pid: u32, graceful: bool) -> Result<(), String> {
    const SIGTERM: i32 = 15;
    const SIGKILL: i32 = 9;
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    let rc = unsafe { kill(pid as i32, if graceful { SIGTERM } else { SIGKILL }) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        return Err(format!("cannot signal pid {pid}: {err}"));
    }
    Ok(())
}

pub fn process_name(pid: u32) -> Option<String> {
    std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Parent pid from /proc/<pid>/stat (field after the state, past `comm`).
fn ppid_of(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = stat.rsplit_once(')')?.1;
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// Desktop session variables a root shell loses. Without them the GUI
/// cannot open the user's display ("authorization required, but no
/// authorization protocol specified").
const SESSION_VARS: [&str; 6] = [
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XDG_RUNTIME_DIR",
    "XAUTHORITY",
    "XDG_SESSION_TYPE",
    "DBUS_SESSION_BUS_ADDRESS",
];

/// When run as root (sudo/pkexec), recover the desktop user's session
/// environment: scan /proc for a live process that still owns a display
/// session and copy the missing variables from its /proc/<pid>/environ.
pub fn prepare_gui_env() {
    if effective_uid() != Some(0) {
        return;
    }
    let self_pid = std::process::id();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return;
    };
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == self_pid {
            continue;
        }
        let Some(vars) = read_environ(pid) else {
            continue;
        };
        let has = |k: &str| vars.iter().any(|(key, _)| key == k);
        if !(has("XDG_RUNTIME_DIR") && (has("WAYLAND_DISPLAY") || has("DISPLAY"))) {
            continue;
        }
        for key in SESSION_VARS {
            if std::env::var_os(key).is_none() {
                if let Some((_, value)) = vars.iter().find(|(k, _)| k == key) {
                    std::env::set_var(key, value);
                }
            }
        }
        return;
    }
}

/// Real uid from /proc/self/status, used to detect running under sudo.
fn effective_uid() -> Option<u32> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status
        .lines()
        .find(|l| l.starts_with("Uid:"))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
}

/// Environment pairs from /proc/<pid>/environ.
fn read_environ(pid: u32) -> Option<Vec<(String, String)>> {
    let raw = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    let mut vars = Vec::new();
    for chunk in raw.split(|b| *b == 0) {
        if chunk.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(chunk);
        if let Some((key, value)) = text.split_once('=') {
            vars.push((key.to_string(), value.to_string()));
        }
    }
    Some(vars)
}

pub fn list_processes() -> Result<Vec<ProcessInfo>, String> {
    let mut out = Vec::new();
    let dir = std::fs::read_dir("/proc").map_err(|e| format!("cannot read /proc: {e}"))?;
    for entry in dir {
        let entry = entry.map_err(|e| e.to_string())?;
        let pid: u32 = match entry.file_name().to_string_lossy().parse() {
            Ok(pid) => pid,
            Err(_) => continue,
        };
        let comm = std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .unwrap_or_default()
            .trim()
            .to_string();
        if comm.is_empty() {
            continue;
        }
        let ppid = ppid_of(pid).unwrap_or(0);
        let privileged = std::fs::metadata(format!("/proc/{pid}"))
            .map(|m| m.uid() == 0)
            .unwrap_or(false);
        out.push(ProcessInfo {
            pid,
            name: comm,
            ppid,
            privileged,
        });
    }
    out.sort_by_key(|p| p.pid);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_roundtrip() {
        let bytes = [0x78, 0x56, 0x34, 0x12, 0xbe, 0xba, 0xfe, 0xca];
        let hex = encode_hex(&bytes);
        assert_eq!(hex, "0xcafebabe12345678");

        let mut out = [0u8; 8];
        decode_hex("78563412bebafeca", &mut out).unwrap();
        assert_eq!(out, bytes);

        let mut out = [0u8; 4];
        decode_hex("deadbeef", &mut out).unwrap();
        assert_eq!(out, [0xde, 0xad, 0xbe, 0xef]);
        assert!(decode_hex("nope", &mut out).is_err());
        assert!(decode_hex("0xdeadbeef", &mut out).is_err());
        assert!(decode_hex("deadbee", &mut out).is_err());
    }

    #[test]
    fn parses_proc_maps() {
        let text = concat!(
            "562f85226000-562f85228000 r--p 00000000 00:2a 1311452      /usr/bin/sleep\n",
            "562f85228000-562f8522d000 r-xp 00002000 00:2a 1311452      /usr/bin/sleep\n",
            "7ffd1a3a1000-7ffd1a3c2000 rw-p 00000000 00:00 0            [stack]\n",
            "ffffffffff600000-ffffffffff601000 --xp 00000000 00:00 0    [vsyscall]\n"
        );
        let regions = parse_maps(text);
        assert_eq!(regions.len(), 4);
        assert_eq!(regions[0].start, 0x562f85226000);
        assert_eq!(regions[0].end, 0x562f85228000);
        assert_eq!(regions[0].perms, "r--p");
        assert_eq!(regions[0].name, "/usr/bin/sleep");
        assert_eq!(regions[2].name, "[stack]");
        assert_eq!(regions[3].perms, "--xp");
        assert!(parse_maps("garbage").is_empty());
    }

    #[test]
    fn quoting_and_sizes() {
        assert_eq!(shell_quote("/opt/ramona"), "'/opt/ramona'");
        assert_eq!(shell_quote("my'tool"), "'my'\\''tool'");
        assert_eq!(size_type(1).unwrap(), "u8");
        assert_eq!(size_type(8).unwrap(), "u64");
        assert!(size_type(3).is_err());
    }
}
