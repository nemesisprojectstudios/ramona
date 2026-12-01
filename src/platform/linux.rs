//! Linux backend: `/proc/<pid>/mem` via the standard library only.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};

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
        if !comm.is_empty() {
            out.push(ProcessInfo { pid, name: comm });
        }
    }
    out.sort_by_key(|p| p.pid);
    Ok(out)
}
