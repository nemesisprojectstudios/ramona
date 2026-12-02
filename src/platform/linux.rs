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

use super::ProcessInfo;

enum Backend {
    Local { mem: File },
    Remote(RemoteMem),
}

pub struct Process {
    pid: u32,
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
                    backend: Backend::Local { mem: f },
                })
            }
            Err(e) => e,
        };
        match File::open(&path) {
            Ok(f) => Ok(Process {
                pid,
                backend: Backend::Local { mem: f },
            }),
            Err(read_err)
                if read_err.kind() == std::io::ErrorKind::PermissionDenied
                    && local_err.kind() == std::io::ErrorKind::PermissionDenied =>
            {
                match RemoteMem::spawn(pid) {
                    Ok(remote) => Ok(Process {
                        pid,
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

    pub fn read(&self, addr: u64, buf: &mut [u8]) -> Result<(), String> {
        match &self.backend {
            Backend::Local { mem, .. } => {
                let mut mem = mem;
                mem.seek(SeekFrom::Start(addr))
                    .map_err(|e| format!("seek {addr:#x}: {e}"))?;
                mem.read_exact(buf)
                    .map_err(|e| format!("read {addr:#x}: {e} (unreadable region?)"))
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
                    format!("write {addr:#x}: {e} (region not writable or opened read-only)")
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
    stream: RefCell<BufReader<std::net::TcpStream>>,
}

impl RemoteMem {
    fn spawn(pid: u32) -> Result<RemoteMem, String> {
        let port = free_port()?;
        let exe = std::env::current_exe()
            .map_err(|e| format!("cannot locate own binary: {e}"))?
            .to_string_lossy()
            .to_string();
        let mut child = Command::new("pkexec")
            .arg("sh")
            .arg("-c")
            .arg(format!(
                "exec '{}' --daemon --port {port}",
                shell_quote(&exe)
            ))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("cannot run pkexec: {e} (is polkit installed?)"))?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(300);
        loop {
            if let Some(status) = child.try_wait().ok().flatten() {
                return Err(format!(
                    "polkit authorization ended early (exit status: {status})"
                ));
            }
            match std::net::TcpStream::connect(("127.0.0.1", port)) {
                Ok(stream) => {
                    let remote = RemoteMem {
                        child: RefCell::new(child),
                        stream: RefCell::new(BufReader::new(stream)),
                    };
                    remote
                        .call(&format!("{{\"cmd\":\"attach\",\"pid\":{pid}}}"))
                        .map_err(|e| format!("elevated helper refused pid {pid}: {e}"))?;
                    return Ok(remote);
                }
                Err(_) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
                Err(_) => return Err("timed out waiting for the polkit authorization".to_string()),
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
    }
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

fn decode_hex(hex: &str, buf: &mut [u8]) -> Result<(), String> {
    let value = crate::value::parse_addr(hex)?;
    for (i, byte) in buf.iter_mut().enumerate() {
        *byte = (value >> (i * 8)) as u8;
    }
    Ok(())
}

/// Parent pid from /proc/<pid>/stat (field after the state, past `comm`).
fn ppid_of(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = stat.rsplit_once(')')?.1;
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// When run as root via sudo, the display session still belongs to the
/// invoking user: X rejects root with "authorization required". Point the
/// X11/Wayland environment at the invoking user's session so the GUI opens.
pub fn prepare_gui_env() {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let euid = status
        .lines()
        .find(|l| l.starts_with("Uid:"))
        .and_then(|l| l.split_whitespace().nth(2))
        .and_then(|s| s.parse::<u32>().ok());
    if euid != Some(0) {
        return;
    }
    let identified = std::env::var("PKEXEC_UID")
        .or_else(|_| std::env::var("SUDO_USER"))
        .or_else(|_| std::env::var("DOAS_USER"));
    let Ok(user) = identified else {
        return;
    };
    let found = if user.parse::<u32>().is_err() {
        passwd_entry(&user)
    } else {
        passwd_by_uid(user.parse().unwrap_or(0))
    };
    let Some((uid, home)) = found else {
        return;
    };
    let runtime = format!("/run/user/{uid}");
    if std::env::var_os("XAUTHORITY").is_none() {
        let candidates = [
            format!("{home}/.Xauthority"),
            format!("{runtime}/gdm/Xauthority"),
        ];
        for candidate in &candidates {
            if std::path::Path::new(candidate).exists() {
                std::env::set_var("XAUTHORITY", candidate);
                break;
            }
        }
        if std::env::var_os("XAUTHORITY").is_none() {
            if let Ok(entries) = std::fs::read_dir(&runtime) {
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    if name.to_string_lossy().starts_with(".mutter-Xwaylandauth") {
                        std::env::set_var("XAUTHORITY", entry.path());
                        break;
                    }
                }
            }
        }
    }
    if std::env::var_os("XDG_RUNTIME_DIR").is_none() && std::path::Path::new(&runtime).is_dir() {
        std::env::set_var("XDG_RUNTIME_DIR", runtime);
    }
}

fn passwd_by_uid(uid: u32) -> Option<(u32, String)> {
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    for line in passwd.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() >= 6 && fields[2].parse::<u32>().ok() == Some(uid) {
            return Some((uid, fields[5].to_string()));
        }
    }
    None
}

/// `(uid, home)` for a user name from /etc/passwd.
fn passwd_entry(name: &str) -> Option<(u32, String)> {
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    for line in passwd.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() >= 6 && fields[0] == name {
            return fields[2]
                .parse()
                .ok()
                .map(|uid| (uid, fields[5].to_string()));
        }
    }
    None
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
        decode_hex(&hex, &mut out).unwrap();
        assert_eq!(out, bytes);

        let mut out = [0u8; 4];
        decode_hex("0xdeadbeef", &mut out).unwrap();
        assert_eq!(out, [0xef, 0xbe, 0xad, 0xde]);
        assert!(decode_hex("nope", &mut out).is_err());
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
