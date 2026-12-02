//! Linux backend: `/proc/<pid>/mem` via the standard library only.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::MetadataExt;

use super::ProcessInfo;

pub struct Process {
    pid: u32,
    mem: File,
}

impl Process {
    /// Opens the target's memory. Prefers read+write; falls back to
    /// read-only when write permission is missing (writes then fail
    /// with a clear error).
    pub fn open(pid: u32) -> Result<Process, String> {
        let path = format!("/proc/{pid}/mem");
        let mem = match File::options().read(true).write(true).open(&path) {
            Ok(f) => f,
            Err(_) => File::open(&path)
                .map_err(|e| format!("cannot open memory of pid {pid}: {e} (check ptrace permissions, e.g. /proc/sys/kernel/yama/ptrace_scope)"))?,
        };
        Ok(Process { pid, mem })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn read(&self, addr: u64, buf: &mut [u8]) -> Result<(), String> {
        let mut mem = &self.mem;
        mem.seek(SeekFrom::Start(addr))
            .map_err(|e| format!("seek {addr:#x}: {e}"))?;
        mem.read_exact(buf)
            .map_err(|e| format!("read {addr:#x}: {e} (unreadable region?)"))
    }

    pub fn write(&self, addr: u64, data: &[u8]) -> Result<(), String> {
        let mut mem = &self.mem;
        mem.seek(SeekFrom::Start(addr))
            .map_err(|e| format!("seek {addr:#x}: {e}"))?;
        mem.write_all(data)
            .map_err(|e| format!("write {addr:#x}: {e} (region not writable or opened read-only)"))
    }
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
    let user = std::env::var("SUDO_USER")
        .or_else(|_| std::env::var("DOAS_USER"))
        .unwrap_or_default();
    if user.is_empty() {
        return;
    }
    let Some((uid, home)) = passwd_entry(&user) else {
        return;
    };
    if std::env::var_os("XAUTHORITY").is_none() {
        let xauth = format!("{home}/.Xauthority");
        if std::path::Path::new(&xauth).exists() {
            std::env::set_var("XAUTHORITY", xauth);
        }
    }
    if std::env::var_os("XDG_RUNTIME_DIR").is_none() {
        let dir = format!("/run/user/{uid}");
        if std::path::Path::new(&dir).is_dir() {
            std::env::set_var("XDG_RUNTIME_DIR", dir);
        }
    }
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
