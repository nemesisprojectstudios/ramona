//! Platform abstraction: process listing, attaching, and memory read/write.
//!
//! Each supported OS provides an `imp` module behind `cfg`; both expose the
//! same surface: `ProcessInfo`, `Process::open`, `Process::read`,
//! `Process::write`, and `list_processes`.

#[derive(Clone, Debug)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
}

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod imp;

#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod imp;

pub use imp::{list_processes, Process};
