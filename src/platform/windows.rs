//! Windows backend: kernel32 via hand-rolled FFI (no windows-sys/winapi dependency).

use super::{image_sections, MemRegion, ProcessInfo};

type Handle = isize;

const INVALID_HANDLE_VALUE: Handle = -1;
const TH32CS_SNAPPROCESS: u32 = 0x2;
/// Modules of a process, 64-bit and 32-bit ones.
const TH32CS_SNAPMODULES: u32 = 0x8 | 0x10;
const ERROR_ACCESS_DENIED: i32 = 5;
const ERROR_BAD_LENGTH: i32 = 24;
const PROCESS_VM_WRITING: u32 = 0x0008 | 0x0020;
/// What `Process::open` asks for: change, read and write memory, query.
const PROCESS_ACCESS: u32 = 0x0008 | 0x0010 | 0x0020 | 0x0400 | 0x1000;

#[repr(C)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

#[repr(C)]
struct ModuleEntry32W {
    dw_size: u32,
    th32_module_id: u32,
    th32_process_id: u32,
    glblcnt_usage: u32,
    proccnt_usage: u32,
    mod_base_addr: usize,
    mod_base_size: u32,
    h_module: Handle,
    sz_module: [u16; 256],
    sz_exe_path: [u16; 260],
}

extern "system" {
    fn OpenProcess(desired_access: u32, inherit_handle: i32, pid: u32) -> Handle;
    fn CloseHandle(handle: Handle) -> i32;
    fn ReadProcessMemory(
        process: Handle,
        base: *const u8,
        buffer: *mut u8,
        size: usize,
        read: *mut usize,
    ) -> i32;
    fn WriteProcessMemory(
        process: Handle,
        base: *mut u8,
        buffer: *const u8,
        size: usize,
        written: *mut usize,
    ) -> i32;
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
    fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
    fn Module32FirstW(snapshot: Handle, entry: *mut ModuleEntry32W) -> i32;
    fn Module32NextW(snapshot: Handle, entry: *mut ModuleEntry32W) -> i32;
    fn VirtualQueryEx(
        process: Handle,
        address: *const u8,
        buffer: *mut MemoryBasicInformation,
        length: usize,
    ) -> usize;
    fn TerminateProcess(process: Handle, exit_code: u32) -> i32;
}

const MEM_COMMIT: u32 = 0x1000;

#[repr(C)]
struct MemoryBasicInformation {
    base_address: usize,
    allocation_base: usize,
    allocation_protect: u32,
    alignment1: u32,
    region_size: usize,
    state: u32,
    protect: u32,
    type_: u32,
    alignment2: u32,
}

/// Why OpenProcess failed; call it directly afterwards.
fn open_error(pid: u32) -> String {
    let e = std::io::Error::last_os_error();
    let hint = if e.raw_os_error() == Some(ERROR_ACCESS_DENIED) {
        " (the target needs administrator rights or is protected)"
    } else {
        ""
    };
    format!("cannot open process {pid}: {e}{hint}")
}

/// Address range and path of every module of a process. Empty when Windows
/// refuses the list: the regions then have no names.
fn modules(pid: u32) -> Vec<(u64, u64, String)> {
    let mut out = Vec::new();
    // The list can change while Windows copies it; the documentation asks for
    // another try then.
    let snapshot = (0..10)
        .map(|_| unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULES, pid) })
        .find(|s| {
            *s != INVALID_HANDLE_VALUE
                || std::io::Error::last_os_error().raw_os_error() != Some(ERROR_BAD_LENGTH)
        });
    let Some(snapshot) = snapshot.filter(|s| *s != INVALID_HANDLE_VALUE) else {
        return out;
    };
    let mut entry = ModuleEntry32W {
        dw_size: std::mem::size_of::<ModuleEntry32W>() as u32,
        th32_module_id: 0,
        th32_process_id: 0,
        glblcnt_usage: 0,
        proccnt_usage: 0,
        mod_base_addr: 0,
        mod_base_size: 0,
        h_module: 0,
        sz_module: [0; 256],
        sz_exe_path: [0; 260],
    };
    let mut more = unsafe { Module32FirstW(snapshot, &mut entry) };
    while more != 0 {
        let start = entry.mod_base_addr as u64;
        let end = start + u64::from(entry.mod_base_size);
        out.push((start, end, utf16_to_string(&entry.sz_exe_path)));
        more = unsafe { Module32NextW(snapshot, &mut entry) };
    }
    unsafe { CloseHandle(snapshot) };
    out
}

/// Committed memory ranges of a process, via VirtualQueryEx. Regions inside a
/// module carry its path as their name, others have none.
pub fn memory_regions(pid: u32) -> Result<Vec<MemRegion>, String> {
    let handle = unsafe { OpenProcess(0x0400 | 0x0010, 0, pid) };
    if handle == 0 {
        return Err(open_error(pid));
    }
    let regions = regions_from_handle(handle, pid);
    unsafe { CloseHandle(handle) };
    regions
}

fn read_handle(handle: Handle, addr: u64, buf: &mut [u8]) -> bool {
    let mut got = 0usize;
    let ok = unsafe {
        ReadProcessMemory(
            handle,
            addr as *const u8,
            buf.as_mut_ptr(),
            buf.len(),
            &mut got,
        )
    };
    ok != 0 && got == buf.len()
}

/// VirtualQueryEx walk over an already-open process handle. That needs the
/// query right (0x0400); without it, the sections that the headers of the
/// modules list are all there is to tell.
fn regions_from_handle(handle: Handle, pid: u32) -> Result<Vec<MemRegion>, String> {
    let modules = modules(pid);
    let mut regions = Vec::new();
    let mut address = 0usize;
    let mut mbi = MemoryBasicInformation {
        base_address: 0,
        allocation_base: 0,
        allocation_protect: 0,
        alignment1: 0,
        region_size: 0,
        state: 0,
        protect: 0,
        type_: 0,
        alignment2: 0,
    };
    loop {
        let got = unsafe {
            VirtualQueryEx(
                handle,
                address as *const u8,
                &mut mbi,
                std::mem::size_of::<MemoryBasicInformation>(),
            )
        };
        if got == 0 {
            break;
        }
        if mbi.state == MEM_COMMIT {
            let start = mbi.base_address as u64;
            let module = modules.iter().find(|(s, e, _)| (*s..*e).contains(&start));
            regions.push(MemRegion {
                start,
                end: mbi.base_address.wrapping_add(mbi.region_size) as u64,
                perms: protect_perms(mbi.protect).to_string(),
                name: module.map_or_else(String::new, |(_, _, path)| path.clone()),
            });
        }
        address = mbi.base_address.wrapping_add(mbi.region_size);
        if mbi.region_size == 0 {
            break;
        }
    }
    if !regions.is_empty() {
        return Ok(regions);
    }
    let refused = std::io::Error::last_os_error();
    for (start, _, path) in &modules {
        let mut header = [0; 0x1000];
        if read_handle(handle, *start, &mut header) {
            regions.extend(image_sections(*start, &header, path));
        }
    }
    if regions.is_empty() {
        return Err(format!(
            "cannot list the memory of process {pid}: {refused}, and none of its {} listed \
             modules has a readable header",
            modules.len()
        ));
    }
    regions.sort_by_key(|r| r.start);
    Ok(regions)
}

/// PAGE_* protection to rwx-style string.
fn protect_perms(protect: u32) -> &'static str {
    match protect {
        0x02 => "r--",
        0x04 | 0x08 => "rw-",
        0x10 => "--x",
        0x20 => "r-x",
        0x40 | 0x80 => "rwx",
        _ => "---",
    }
}

/// OS processes users must not tamper with (blocklist; ownership tokens
/// would need more FFI than this dependency-free backend allows).
const SYSTEM_PROCESSES: [&str; 12] = [
    "system",
    "registry",
    "memcompression",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "svchost.exe",
    "dwm.exe",
    "fontdrvhost.exe",
];

fn utf16_to_string(w: &[u16]) -> String {
    let len = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..len])
}

pub struct Process {
    pid: u32,
    handle: Handle,
    right: u32,
}

impl Process {
    pub fn open(pid: u32) -> Result<Process, String> {
        Process::open_with(pid, None)
    }

    /// Opens with exactly this access mask instead of the default 0x1438.
    pub fn open_with(pid: u32, right: Option<u32>) -> Result<Process, String> {
        let right = right.unwrap_or(PROCESS_ACCESS);
        let handle = unsafe { OpenProcess(right, 0, pid) };
        if handle == 0 {
            return Err(open_error(pid));
        }
        Ok(Process { pid, handle, right })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// True when the process was opened read-only (writes will fail).
    pub fn read_only(&self) -> bool {
        // Generic rights, from 0x02000000 up, do not show what they include.
        self.right < 0x0200_0000 && self.right & PROCESS_VM_WRITING != PROCESS_VM_WRITING
    }

    pub fn read(&self, addr: u64, buf: &mut [u8]) -> Result<(), String> {
        if !read_handle(self.handle, addr, buf) {
            return Err(format!(
                "read {addr:#x} failed (unreadable region or access denied)"
            ));
        }
        Ok(())
    }

    pub fn write(&self, addr: u64, data: &[u8]) -> Result<(), String> {
        let mut put = 0usize;
        let ok = unsafe {
            WriteProcessMemory(
                self.handle,
                addr as *mut u8,
                data.as_ptr(),
                data.len(),
                &mut put,
            )
        };
        if ok == 0 || put != data.len() {
            return Err(format!(
                "write {addr:#x} failed (region not writable or access denied)"
            ));
        }
        Ok(())
    }

    /// Open files are only handed over on Linux.
    pub(crate) fn share(&self, _socket: i32) -> Result<(), String> {
        Err("only on Linux".to_string())
    }

    /// Committed memory ranges of the attached process, via the handle
    /// held at open time.
    pub fn regions(&self) -> Result<Vec<MemRegion>, String> {
        regions_from_handle(self.handle, self.pid)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.handle) };
    }
}

/// Launches a child process with inherited stdio; returns the handle so
/// the caller can track it.
pub fn launch(path: &str, args: &[String]) -> Result<std::process::Child, String> {
    std::process::Command::new(path)
        .args(args)
        .spawn()
        .map_err(|e| format!("cannot launch {path}: {e}"))
}

/// Ends a process. Windows has no SIGTERM equivalent, so both graceful
/// and hard termination use TerminateProcess.
pub fn kill_process(pid: u32, _graceful: bool) -> Result<(), String> {
    const PROCESS_TERMINATE: u32 = 0x0001;
    let handle = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
    if handle == 0 {
        return Err(format!(
            "OpenProcess({pid}) failed (access denied or process gone)"
        ));
    }
    let ok = unsafe { TerminateProcess(handle, 1) };
    unsafe { CloseHandle(handle) };
    if ok == 0 {
        return Err(format!("TerminateProcess({pid}) failed"));
    }
    Ok(())
}

pub fn process_name(pid: u32) -> Option<String> {
    list_processes()
        .ok()?
        .into_iter()
        .find(|p| p.pid == pid)
        .map(|p| p.name)
}

pub fn list_processes() -> Result<Vec<ProcessInfo>, String> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err("CreateToolhelp32Snapshot failed".to_string());
    }
    let mut out = Vec::new();
    let mut entry = ProcessEntry32W {
        dw_size: std::mem::size_of::<ProcessEntry32W>() as u32,
        cnt_usage: 0,
        th32_process_id: 0,
        th32_default_heap_id: 0,
        th32_module_id: 0,
        cnt_threads: 0,
        th32_parent_process_id: 0,
        pc_pri_class_base: 0,
        dw_flags: 0,
        sz_exe_file: [0; 260],
    };
    if unsafe { Process32FirstW(snapshot, &mut entry) } != 0 {
        loop {
            let name = utf16_to_string(&entry.sz_exe_file);
            let pid = entry.th32_process_id;
            let privileged = pid <= 4 || SYSTEM_PROCESSES.contains(&name.to_lowercase().as_str());
            out.push(ProcessInfo {
                pid,
                name,
                ppid: entry.th32_parent_process_id,
                privileged,
            });
            if unsafe { Process32NextW(snapshot, &mut entry) } == 0 {
                break;
            }
        }
    }
    unsafe { CloseHandle(snapshot) };
    out.sort_by_key(|p| p.pid);
    Ok(out)
}
