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

/// Spawns `path` as a child of this process, inheriting stdio. Children of
/// ramona are ptrace-attachable without elevation (yama ptrace_scope
/// allows tracing your own descendants).
pub fn launch(path: &str, args: &[String]) -> Result<std::process::Child, String> {
    imp::launch(path, args)
}

/// Ends a process: `graceful` sends SIGTERM on Linux; on Windows both forms
/// use TerminateProcess (no signal equivalent exists).
pub fn kill_process(pid: u32, graceful: bool) -> Result<(), String> {
    imp::kill_process(pid, graceful)
}

/// Best-effort process name for display ("unknown" when unavailable).
pub fn process_name(pid: u32) -> Option<String> {
    imp::process_name(pid)
}

/// Collapses /proc-maps style region lists into named ranges: adjacent
/// mappings with the same name and permissions become one range, so a
/// library's many small maps show as a single row.
pub fn merge_regions(regions: &[MemRegion]) -> Vec<MemRegion> {
    let mut sorted: Vec<MemRegion> = regions.to_vec();
    sorted.sort_by_key(|r| r.start);
    let mut out: Vec<MemRegion> = Vec::new();
    for r in sorted {
        match out.last_mut() {
            Some(last) if last.end == r.start && last.name == r.name && last.perms == r.perms => {
                last.end = r.end;
            }
            _ => out.push(r),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(start: u64, end: u64, perms: &str, name: &str) -> MemRegion {
        MemRegion {
            start,
            end,
            perms: perms.to_string(),
            name: name.to_string(),
        }
    }

    #[test]
    fn merges_adjacent_same_name_regions() {
        let merged = merge_regions(&[
            region(0x2000, 0x3000, "r-xp", "/bin/sh"),
            region(0x1000, 0x2000, "r--p", "/bin/sh"),
            region(0x3000, 0x5000, "r-xp", "/bin/sh"),
            region(0x5000, 0x6000, "rw-p", "/bin/sh"),
            region(0x9000, 0xa000, "rw-p", "[heap]"),
        ]);
        assert_eq!(merged.len(), 4);
        assert_eq!(merged[0].start, 0x1000);
        assert_eq!(merged[0].end, 0x2000);
        assert_eq!(merged[1].start, 0x2000);
        assert_eq!(merged[1].end, 0x5000);
        assert_eq!(merged[3].name, "[heap]");
    }

    #[test]
    fn merge_keeps_gaps_and_lone_regions() {
        let merged = merge_regions(&[
            region(0x1000, 0x2000, "rw-p", "[anon]"),
            region(0x3000, 0x4000, "rw-p", "[anon]"),
        ]);
        assert_eq!(merged.len(), 2);
        assert!(merge_regions(&[]).is_empty());
    }
}
