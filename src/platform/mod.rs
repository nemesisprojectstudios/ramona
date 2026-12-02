//! Platform abstraction: process listing, attaching, and memory read/write.
//!
//! Each supported OS provides an `imp` module behind `cfg`; both expose the
//! same surface: `ProcessInfo`, `Process::open`, `Process::read`,
//! `Process::write`, and `list_processes`.

/// A listed process. `ppid` is the parent pid (0 = none/unknown);
/// `privileged` marks processes users normally must not tamper with
/// (root-owned on Linux; system processes on Windows).
#[derive(Clone, Debug)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    pub ppid: u32,
    pub privileged: bool,
}

/// One memory mapping of a process: half-open range [start, end), access
/// permissions ("rwx"), and backing file name when known.
#[derive(Clone, Debug)]
pub struct MemRegion {
    pub start: u64,
    pub end: u64,
    pub perms: String,
    pub name: String,
}

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod imp;

#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod imp;

pub use imp::{list_processes, memory_regions, Process};

#[cfg(target_os = "linux")]
pub use imp::prepare_gui_env;

/// No display fix-up needed off Linux (sudo keeps the user session intact).
#[cfg(not(target_os = "linux"))]
pub fn prepare_gui_env() {}
