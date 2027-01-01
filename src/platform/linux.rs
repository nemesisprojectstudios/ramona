//! Linux backend: `/proc/<pid>/mem` via the standard library only.
//!
//! When a process cannot be opened because of ptrace permissions, ramona
//! elevates through polkit: it spawns a second, root-owned instance of
//! itself in daemon mode via `pkexec` (this triggers the polkit agent
//! dialog) and serves reads/writes/regions through it over the child's
//! stdin/stdout, so the GUI/CLI stays unprivileged and no `sudo` is needed.
//! Programs embedding this library must route `--daemon --stdio` to
//! `daemon::serve_stdio`, because the helper is their own executable.

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use super::{MemRegion, ProcessInfo};
use crate::value;

enum Backend {
    /// `maps` is set when the elevated helper opened the files: this process
    /// may use them, but not open them itself.
    Local {
        mem: File,
        maps: Option<File>,
    },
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
                    backend: Backend::Local { mem: f, maps: None },
                })
            }
            Err(e) => e,
        };
        match File::open(&path) {
            Ok(f) => Ok(Process {
                pid,
                read_only: true,
                backend: Backend::Local { mem: f, maps: None },
            }),
            Err(read_err)
                if read_err.kind() == std::io::ErrorKind::PermissionDenied
                    && local_err.kind() == std::io::ErrorKind::PermissionDenied =>
            {
                match RemoteMem::spawn(pid) {
                    Ok(backend) => Ok(Process {
                        pid,
                        read_only: false,
                        backend,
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

    /// Access masks belong to Windows; here only None works.
    pub fn open_with(pid: u32, right: Option<u32>) -> Result<Process, String> {
        if right.is_some() {
            return Err("an access right can only be chosen on Windows".to_string());
        }
        Process::open(pid)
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
            Backend::Local { mem, .. } => mem.read_exact_at(buf, addr).map_err(|e| {
                format!(
                    "read {addr:#x}: {e} (address not mapped in the target? \
                     list valid ranges with: ramona regions {})",
                    self.pid
                )
            }),
            Backend::Remote(remote) => remote.read(addr, buf),
        }
    }

    pub fn write(&self, addr: u64, data: &[u8]) -> Result<(), String> {
        match &self.backend {
            Backend::Local { mem, .. } => mem.write_all_at(data, addr).map_err(|e| {
                format!(
                    "write {addr:#x}: {e} (region not writable, opened read-only, \
                     or not mapped? see: ramona regions {})",
                    self.pid
                )
            }),
            Backend::Remote(remote) => remote.write(addr, data),
        }
    }

    /// Memory ranges of the target. Local backends read
    /// /proc/<pid>/maps; elevated (Remote) backends ask the root-owned
    /// helper daemon, because the unprivileged ramona process cannot read
    /// another user's maps file even though the helper can.
    pub fn regions(&self) -> Result<Vec<MemRegion>, String> {
        match &self.backend {
            Backend::Local { maps: None, .. } => memory_regions(self.pid),
            Backend::Local {
                maps: Some(maps), ..
            } => {
                let mut maps = maps;
                let mut text = String::new();
                maps.seek(SeekFrom::Start(0))
                    .and_then(|_| maps.read_to_string(&mut text))
                    .map_err(|e| format!("cannot read the maps of pid {}: {e}", self.pid))?;
                if text.is_empty() {
                    return Err(format!("process {} is gone", self.pid));
                }
                Ok(parse_maps(&text))
            }
            Backend::Remote(remote) => remote.regions(),
        }
    }

    /// The helper's side of the handover: sends this process's open memory
    /// and maps files over `socket`.
    pub(crate) fn share(&self, socket: RawFd) -> Result<(), String> {
        let Backend::Local { mem, .. } = &self.backend else {
            return Err("nothing to share".to_string());
        };
        let maps = File::open(format!("/proc/{}/maps", self.pid)).map_err(|e| e.to_string())?;
        send_files(socket, [mem, &maps]).map_err(|e| format!("cannot pass the files: {e}"))
    }
}

#[repr(C)]
struct IoVec {
    base: *mut u8,
    len: usize,
}

#[repr(C)]
struct MsgHdr {
    name: *mut u8,
    name_len: u32,
    iov: *mut IoVec,
    iov_len: usize,
    control: *mut Control,
    control_len: usize,
    flags: i32,
}

/// One SCM_RIGHTS control message with two descriptors.
#[repr(C)]
struct Control {
    len: usize,
    level: i32,
    kind: i32,
    fds: [RawFd; 2],
}

const SOL_SOCKET: i32 = 1;
const SCM_RIGHTS: i32 = 1;
const MSG_NOSIGNAL: i32 = 0x4000;
const MSG_CMSG_CLOEXEC: i32 = 0x4000_0000;

extern "C" {
    fn sendmsg(fd: RawFd, message: *const MsgHdr, flags: i32) -> isize;
    fn recvmsg(fd: RawFd, message: *mut MsgHdr, flags: i32) -> isize;
}

/// Runs `call` on a message of one byte that carries `control`.
fn with_message(control: &mut Control, call: impl FnOnce(&mut MsgHdr) -> isize) -> isize {
    let mut byte = 0u8;
    let mut iov = IoVec {
        base: &mut byte,
        len: 1,
    };
    call(&mut MsgHdr {
        name: std::ptr::null_mut(),
        name_len: 0,
        iov: &mut iov,
        iov_len: 1,
        control,
        control_len: std::mem::size_of::<Control>(),
        flags: 0,
    })
}

fn send_files(socket: RawFd, files: [&File; 2]) -> std::io::Result<()> {
    let mut control = Control {
        len: std::mem::size_of::<Control>(),
        level: SOL_SOCKET,
        kind: SCM_RIGHTS,
        fds: files.map(|f| f.as_raw_fd()),
    };
    let sent = with_message(&mut control, |m| unsafe {
        sendmsg(socket, m, MSG_NOSIGNAL)
    });
    if sent == 1 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// None unless exactly two descriptors came.
fn receive_files(socket: RawFd) -> Option<[File; 2]> {
    let mut control = Control {
        len: 0,
        level: 0,
        kind: 0,
        fds: [-1; 2],
    };
    let got = with_message(&mut control, |m| unsafe {
        recvmsg(socket, m, MSG_CMSG_CLOEXEC)
    });
    let complete = got == 1
        && control.len == std::mem::size_of::<Control>()
        && (control.level, control.kind) == (SOL_SOCKET, SCM_RIGHTS);
    // The kernel made these for us just now; nobody else owns them.
    complete.then(|| control.fds.map(|fd| unsafe { File::from_raw_fd(fd) }))
}

/// Largest transfer per helper request; bigger accesses are split.
const HELPER_CHUNK: usize = 1 << 20;
/// A stuck helper must surface as an error instead of freezing the GUI.
const HELPER_TIMEOUT: Duration = Duration::from_secs(5);
const POLKIT_TIMEOUT: Duration = Duration::from_secs(120);

/// A root-owned ramona daemon (spawned via pkexec) serving this process's
/// memory over the JSON protocol on its stdin/stdout. Private pipes rather
/// than a loopback port: any local user could connect to a port and use the
/// root helper.
struct RemoteMem {
    child: Option<Mutex<Child>>,
    /// None once the exchange broke: a late reply must never be taken for
    /// the answer to the next request.
    link: Mutex<Option<Link>>,
    /// Where the helper sends its files. The helper ends only when this is
    /// closed too.
    socket: Option<UnixStream>,
}

struct Link {
    requests: Box<dyn Write + Send>,
    replies: Receiver<String>,
}

impl Link {
    fn new(requests: impl Write + Send + 'static, replies: impl Read + Send + 'static) -> Link {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(replies).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Link {
            requests: Box::new(requests),
            replies: rx,
        }
    }

    fn call(&mut self, req: &str, timeout: Duration) -> Result<crate::json::Json, String> {
        self.requests
            .write_all(format!("{req}\n").as_bytes())
            .and_then(|_| self.requests.flush())
            .map_err(|e| format!("helper connection error: {e}"))?;
        let line = self.replies.recv_timeout(timeout).map_err(|e| match e {
            mpsc::RecvTimeoutError::Timeout => "helper timed out".to_string(),
            mpsc::RecvTimeoutError::Disconnected => "helper closed the connection".to_string(),
        })?;
        crate::json::parse(line.trim()).map_err(|e| format!("helper: {e}"))
    }
}

/// The session's terminal polkit agent, registered once and kept alive
/// for the whole ramona run. The `Child` handle is retained only so the
/// agent can be reaped if it exits; it is never killed.
static TTY_AGENT: OnceLock<Mutex<Option<Child>>> = OnceLock::new();

/// Makes sure a polkit agent can answer for this process when the desktop
/// has none: when stdin is a terminal, registers pkttyagent (once per session
/// unless it died, in which case it is respawned) and gives the authority
/// time to see it. Returns true when a terminal agent is answering.
fn ensure_tty_agent() -> bool {
    let slot = TTY_AGENT.get_or_init(|| Mutex::new(None));
    let Ok(mut guard) = slot.lock() else {
        return false;
    };
    if let Some(child) = guard.as_mut() {
        match child.try_wait() {
            Ok(None) => return true,
            Ok(Some(_)) | Err(_) => *guard = None,
        }
    }
    if !stdin_is_tty() {
        return false;
    }
    match spawn_tty_agent() {
        Ok(child) => {
            std::thread::sleep(std::time::Duration::from_millis(300));
            *guard = Some(child);
            true
        }
        Err(_) => false,
    }
}

impl RemoteMem {
    /// Asks for authorization, then takes over the files the helper opened.
    /// Only if that fails does the helper stay, to serve every access.
    fn spawn(pid: u32) -> Result<Backend, String> {
        let exe = std::env::current_exe().map_err(|e| format!("cannot locate own binary: {e}"))?;
        eprintln!(
            "ramona: waiting for polkit authorization for pid {pid} — \
             a dialog or terminal prompt should appear (up to 2 minutes)…"
        );
        let (child, link, socket) = authorize(&exe)?;
        let remote = RemoteMem {
            child: Some(Mutex::new(child)),
            link: Mutex::new(Some(link)),
            socket: Some(socket),
        };
        remote
            .call(&format!("{{\"cmd\":\"attach\",\"pid\":{pid}}}"))
            .map_err(|e| format!("elevated helper refused pid {pid}: {e}"))?;
        Ok(match remote.take_files() {
            Some([mem, maps]) => Backend::Local {
                mem,
                maps: Some(maps),
            },
            None => Backend::Remote(remote),
        })
    }

    fn take_files(&self) -> Option<[File; 2]> {
        let socket = self.socket.as_ref()?;
        self.call("{\"cmd\":\"share\"}").ok()?;
        socket.set_read_timeout(Some(HELPER_TIMEOUT)).ok()?;
        let [mem, mut maps] = receive_files(socket.as_raw_fd())?;
        // A kernel may refuse what another user opened.
        let mut first = [0; 1];
        maps.read_exact(&mut first).ok()?;
        Some([mem, maps])
    }

    /// Sends one request line and returns the reply, or the helper's error.
    fn call(&self, req: &str) -> Result<crate::json::Json, String> {
        let mut link = self.link.lock().unwrap_or_else(|e| e.into_inner());
        let reply = link
            .as_mut()
            .ok_or("helper connection lost, attach again")?
            .call(req, HELPER_TIMEOUT);
        let reply = match reply {
            Ok(reply) => reply,
            Err(e) => {
                *link = None;
                return Err(e);
            }
        };
        if reply.get("ok") == Some(&crate::json::Json::Bool(true)) {
            Ok(reply)
        } else {
            Err(reply
                .get("error")
                .and_then(crate::json::Json::as_str)
                .unwrap_or("helper request failed")
                .to_string())
        }
    }

    fn read(&self, addr: u64, buf: &mut [u8]) -> Result<(), String> {
        for (i, chunk) in buf.chunks_mut(HELPER_CHUNK).enumerate() {
            // Addresses travel as 0x-hex strings: JSON numbers (f64) lose
            // precision above 2^53, which corrupts kernel-space mappings.
            let addr = addr + (i * HELPER_CHUNK) as u64;
            let reply = self.call(&format!(
                "{{\"cmd\":\"read\",\"addr\":\"{addr:#x}\",\"len\":{}}}",
                chunk.len()
            ))?;
            let hex = reply
                .get("hex")
                .and_then(crate::json::Json::as_str)
                .ok_or("helper returned no data")?;
            decode_hex(hex, chunk)?;
        }
        Ok(())
    }

    fn write(&self, addr: u64, data: &[u8]) -> Result<(), String> {
        for (i, chunk) in data.chunks(HELPER_CHUNK).enumerate() {
            let addr = addr + (i * HELPER_CHUNK) as u64;
            self.call(&format!(
                "{{\"cmd\":\"write\",\"addr\":\"{addr:#x}\",\"hex\":\"{}\"}}",
                value::encode_hex(chunk)
            ))?;
        }
        Ok(())
    }

    /// Memory ranges of the target, served by the elevated helper (the
    /// unprivileged ramona process cannot read the maps file itself).
    fn regions(&self) -> Result<Vec<MemRegion>, String> {
        parse_regions_reply(&self.call("{\"cmd\":\"regions\"}")?)
    }
}

/// Parses the daemon's `regions` reply. Addresses arrive as 0x-hex
/// strings because JSON numbers (f64) cannot hold full 64-bit values
/// exactly.
fn parse_regions_reply(reply: &crate::json::Json) -> Result<Vec<MemRegion>, String> {
    if reply.get("ok") != Some(&crate::json::Json::Bool(true)) {
        return Err(reply
            .get("error")
            .and_then(crate::json::Json::as_str)
            .unwrap_or("helper returned no regions")
            .to_string());
    }
    let items = reply
        .get("regions")
        .and_then(crate::json::Json::as_arr)
        .ok_or_else(|| "helper returned no regions".to_string())?;
    items
        .iter()
        .map(|item| {
            let start = item
                .get("start")
                .and_then(crate::json::Json::as_str)
                .ok_or_else(|| "region missing \"start\"".to_string())?;
            let end = item
                .get("end")
                .and_then(crate::json::Json::as_str)
                .ok_or_else(|| "region missing \"end\"".to_string())?;
            Ok(MemRegion {
                start: crate::value::parse_addr(start)?,
                end: crate::value::parse_addr(end)?,
                perms: item
                    .get("perms")
                    .and_then(crate::json::Json::as_str)
                    .unwrap_or("")
                    .to_string(),
                name: item
                    .get("name")
                    .and_then(crate::json::Json::as_str)
                    .filter(|n| !n.is_empty())
                    .unwrap_or("[anon]")
                    .to_string(),
            })
        })
        .collect()
}

impl Drop for RemoteMem {
    fn drop(&mut self) {
        // Closing the helper's stdin ends it.
        self.socket = None;
        *self.link.get_mut().unwrap_or_else(|e| e.into_inner()) = None;
        if let Some(child) = &mut self.child {
            let _ = child.get_mut().unwrap_or_else(|e| e.into_inner()).wait();
        }
    }
}

/// What pkexec prints when nobody can show a password prompt.
const NO_AGENT: &str = "No authentication agent found";

/// Graphical agents that ship as user services but are not always enabled.
/// shortcut: agents without a service are not started, add them when asked.
const AGENT_SERVICES: [&str; 2] = ["hyprpolkitagent.service", "plasma-polkit-agent.service"];

/// Starts the elevated helper. The running desktop agent is asked first, then
/// an installed one is (re)started, and only then the terminal is used: a text
/// prompt behind a window goes unnoticed.
fn authorize(exe: &Path) -> Result<(Child, Link, UnixStream), String> {
    let mut result = pkexec_daemon(exe);
    let no_agent = |r: &Result<_, String>| matches!(r, Err(e) if e.contains(NO_AGENT));
    if no_agent(&result) && restart_desktop_agent() {
        // The service counts as started before polkit knows the agent.
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(300));
            result = pkexec_daemon(exe);
            if !no_agent(&result) {
                break;
            }
        }
    }
    if no_agent(&result) && ensure_tty_agent() {
        result = pkexec_daemon(exe);
    }
    result
}

/// Restarts rather than starts: an agent that was running when polkitd itself
/// restarted (a system update does that) stays up without being registered.
fn restart_desktop_agent() -> bool {
    AGENT_SERVICES.iter().any(|service| {
        Command::new("systemctl")
            .args(["--user", "restart", service])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

/// Registers a text-mode polkit agent on this process so pkexec can
/// prompt on the terminal when no desktop authentication agent is running
/// (or as a second, terminal-answering agent alongside it). Its stdio
/// stays attached so the "==== AUTHENTICATING ===" prompt is visible.
fn spawn_tty_agent() -> Result<Child, std::io::Error> {
    Command::new("pkttyagent")
        .arg("--process")
        .arg(std::process::id().to_string())
        .spawn()
}

/// One pkexec attempt: starts the elevated daemon and returns its child
/// handle plus the link once it answers. Fails when pkexec exits first or
/// the 2 minute polkit-dialog deadline passes.
fn pkexec_daemon(exe: &Path) -> Result<(Child, Link, UnixStream), String> {
    // A socket instead of a pipe: it can carry open files. As private as one.
    let (requests, stdin) =
        UnixStream::pair().map_err(|e| format!("cannot create a socket pair: {e}"))?;
    let socket = requests
        .try_clone()
        .map_err(|e| format!("cannot create a socket pair: {e}"))?;
    let mut child = Command::new("pkexec")
        // Its own fallback would prompt on the terminal unasked.
        .arg("--disable-internal-agent")
        .arg(exe)
        .args(["--daemon", "--stdio"])
        .stdin(OwnedFd::from(stdin))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            format!(
                "cannot run pkexec: {e} (is polkit installed? an authentication \
                 agent such as polkit-gnome, polkit-kde-agent or lxpolkit \
                 must be running in your desktop session)"
            )
        })?;
    let Some(stdout) = child.stdout.take() else {
        return Err("pkexec started without pipes".to_string());
    };
    let mut link = Link::new(requests, stdout);
    let Err(e) = link.call("{\"cmd\":\"ping\"}", POLKIT_TIMEOUT) else {
        return Ok((child, link, socket));
    };
    let _ = child.kill();
    let status = child
        .wait()
        .map(|s| s.to_string())
        .unwrap_or_else(|e| e.to_string());
    let mut why = String::new();
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.read_to_string(&mut why);
    }
    Err(format!(
        "polkit authorization failed: {e} ({status}) {}. \
         Hint: an authentication agent must be running \
         (hyprpolkitagent, polkit-gnome, polkit-kde-agent, lxpolkit, …); \
         from a terminal ramona can prompt there instead.",
        why.trim()
    ))
}

fn stdin_is_tty() -> bool {
    extern "C" {
        fn isatty(fd: i32) -> i32;
    }
    unsafe { isatty(0) == 1 }
}

fn decode_hex(hex: &str, buf: &mut [u8]) -> Result<(), String> {
    let bytes = value::decode_hex(hex).filter(|b| b.len() == buf.len());
    buf.copy_from_slice(&bytes.ok_or("bad hex payload from helper")?);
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

    /// The elevated path without polkit: helper loop on one side of a pipe
    /// pair, client on the other, accessing this process's own memory.
    #[test]
    fn helper_reads_and_writes_any_length() {
        let (requests_tx, requests_rx) = UnixStream::pair().unwrap();
        let (replies_rx, replies_tx) = std::io::pipe().unwrap();
        let socket = Some(requests_tx.try_clone().unwrap());
        let server = std::thread::spawn(move || {
            let share = requests_rx.try_clone().unwrap();
            crate::daemon::serve_sharing(requests_rx, replies_tx, share.as_raw_fd());
        });
        let remote = RemoteMem {
            child: None,
            link: Mutex::new(Some(Link::new(requests_tx, replies_rx))),
            socket,
        };
        let attach = format!("{{\"cmd\":\"attach\",\"pid\":{}}}", std::process::id());
        remote.call(&attach).unwrap();

        let target = vec![0x5au8; HELPER_CHUNK + 24];
        let addr = target.as_ptr() as u64;
        let mut buf = vec![0u8; target.len()];
        remote.read(addr, &mut buf).unwrap();
        assert_eq!(buf, target);

        // Byte order must survive for every size, not only 1/2/4/8.
        for data in [&[1u8, 2, 3, 4][..], &[9, 8, 7][..], &[0x42; 24][..]] {
            remote.write(addr, data).unwrap();
            let mut back = vec![0u8; data.len()];
            remote.read(addr, &mut back).unwrap();
            assert_eq!(back, data);
        }
        assert!(!remote.regions().unwrap().is_empty());
        // A refused request reports an error and leaves the link usable.
        assert!(remote.read(8, &mut [0; 4]).is_err());
        remote.read(addr, &mut [0; 4]).unwrap();

        // With the files handed over, the helper is not needed any more.
        let [mem, maps] = remote.take_files().unwrap();
        drop(remote);
        server.join().unwrap();
        let process = Process {
            pid: std::process::id(),
            read_only: false,
            backend: Backend::Local {
                mem,
                maps: Some(maps),
            },
        };
        process.write(addr, &[7, 7]).unwrap();
        process.read(addr, &mut buf[..3]).unwrap();
        assert_eq!(buf[..3], [7, 7, target[2]]);
        // Twice: the file has to start over.
        for _ in 0..2 {
            let regions = process.regions().unwrap();
            assert!(regions.iter().any(|r| (r.start..r.end).contains(&addr)));
        }
    }

    #[test]
    fn only_a_helper_shares_its_files() {
        let (client, server) = UnixStream::pair().unwrap();
        let (replies_rx, replies_tx) = std::io::pipe().unwrap();
        let server = std::thread::spawn(move || crate::daemon::serve_pipe(server, replies_tx));
        let remote = RemoteMem {
            child: None,
            link: Mutex::new(Some(Link::new(client.try_clone().unwrap(), replies_rx))),
            socket: Some(client),
        };
        let attach = format!("{{\"cmd\":\"attach\",\"pid\":{}}}", std::process::id());
        remote.call(&attach).unwrap();
        assert!(remote.take_files().is_none());
        drop(remote);
        server.join().unwrap();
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
    fn parses_regions_reply() {
        let reply = crate::json::parse(
            "{\"ok\":true,\"regions\":[{\"start\":\"0x7f0000000000\",\
             \"end\":\"0x7f0000010000\",\"perms\":\"r-xp\",\"name\":\"/usr/bin/sleep\"},\
             {\"start\":\"0x1\",\"end\":\"0x2\",\"perms\":\"rw-p\",\"name\":\"\"}]}",
        )
        .unwrap();
        let regions = parse_regions_reply(&reply).unwrap();
        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].start, 0x7f0000000000);
        assert_eq!(regions[0].end, 0x7f0000010000);
        assert_eq!(regions[0].perms, "r-xp");
        assert_eq!(regions[0].name, "/usr/bin/sleep");
        assert_eq!(regions[1].name, "[anon]");

        let bad = crate::json::parse("{\"ok\":false,\"error\":\"nope\"}").unwrap();
        assert_eq!(parse_regions_reply(&bad).unwrap_err(), "nope");
        let no_array = crate::json::parse("{\"ok\":true}").unwrap();
        assert!(parse_regions_reply(&no_array).is_err());
    }
}
