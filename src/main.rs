use ramona::lineedit;
use ramona::offsetmap::{self, OffsetMap};
use ramona::platform;
use ramona::settings::Settings;
use ramona::value::{self, ValType};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut daemon = false;
    let mut cli = false;
    let mut port = ramona::daemon::DEFAULT_PORT;
    let mut flags = CliFlags::default();
    let mut help = false;
    let mut version = false;
    let mut rest: Vec<String> = Vec::new();
    let mut it = args.iter().map(String::as_str);
    while let Some(arg) = it.next() {
        if arg == "--" {
            rest.extend(it.by_ref().map(String::from));
            break;
        }
        if let Some(long) = arg.strip_prefix("--") {
            match long {
                "daemon" => daemon = true,
                "port" => {
                    port = it
                        .next()
                        .and_then(|p| p.parse().ok())
                        .unwrap_or_else(|| die("--port needs a number".to_string()));
                }
                "cli" => cli = true,
                "safe-mode" => flags.safe = true,
                "show-rootowned" => flags.show_root = true,
                "hide-child" => flags.hide_child = true,
                "help" => help = true,
                "version" => version = true,
                _ => die(format!("unknown option: {arg} (see ramona -h)")),
            }
        } else if arg.len() > 1 && arg.starts_with('-') {
            for ch in arg[1..].chars() {
                match ch {
                    'D' => daemon = true,
                    'C' => cli = true,
                    'S' => flags.safe = true,
                    'r' => flags.show_root = true,
                    'c' => flags.hide_child = true,
                    'h' => help = true,
                    'V' => version = true,
                    _ => die(format!("unknown option: -{ch} (see ramona -h)")),
                }
            }
        } else {
            rest.push(arg.to_string());
        }
    }
    if version {
        println!("ramona v{}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if help {
        usage();
    }
    if flags.any() {
        apply_flags(&flags);
    }
    if daemon {
        if let Err(e) = ramona::daemon::run(port) {
            die(e);
        }
        return;
    }
    if cli {
        cmd_cli();
        return;
    }
    match rest.first().map(String::as_str) {
        None | Some("gui") => {
            ramona::platform::prepare_gui_env();
            if let Err(e) = ramona::app::run() {
                eprintln!("error: {e}");
                std::process::exit(1);
            }
        }
        Some("list") => cmd_list(),
        Some("peek") => cmd_peek(&rest[1..]),
        Some("poke") => cmd_poke(&rest[1..]),
        Some("table") => cmd_table(&rest[1..]),
        Some("regions") => cmd_regions(&rest[1..]),
        Some("launch") => cmd_launch(&rest[1..]),
        Some("-C") | Some("--cli") | Some("cli") => cmd_cli(),
        _ => usage(),
    }
}

#[derive(Default)]
struct CliFlags {
    safe: bool,
    show_root: bool,
    hide_child: bool,
}

impl CliFlags {
    fn any(&self) -> bool {
        self.safe || self.show_root || self.hide_child
    }
}

/// Applies -S / -r / -c to the persisted settings, exactly like the
/// matching toggles in the GUI Settings tab.
fn apply_flags(flags: &CliFlags) {
    let mut settings = Settings::load();
    if flags.safe {
        settings.safe_mode = true;
    }
    if flags.show_root {
        settings.exclude_privileged = false;
    }
    if flags.hide_child {
        settings.exclude_children = true;
    }
    if let Err(e) = settings.save() {
        eprintln!("warning: settings not saved: {e}");
    }
}

fn usage() -> ! {
    eprintln!(
        "ramona v{} — RAM analyser and memory offset explorer

Usage:
  ramona            launch the graphical interface (default)
  ramona gui        same as above
  ramona -D|--daemon [--port N]
                    serve local software over loopback TCP (default port {});
                    JSON-lines protocol: attach, load_map, peek/poke by
                    \"Group::Field\", list_offsets, shutdown (see README)
  ramona list
  ramona peek <pid> <addr> <type>
  ramona poke <pid> <addr> <type> <value>
  ramona table <pid> <addr> <type> <count> [stride]
                    live table of values at <count> addresses, like the GUI
  ramona regions <pid>
                    list the readable/writable memory ranges of the process
  ramona launch <exe> [args...]
                    start an executable as a child of ramona, attach to it,
                    and open the interactive console (no elevation needed)
  ramona -C|--cli [flags]
                    interactive mode (list/attach/peek/poke/table/map/watch)

Options:
  -C, --cli            interactive mode
  -D, --daemon         daemon mode (--port N)
  -S, --safe-mode      enable safe mode (locks process filters ON, saved)
  -r, --show-rootowned show root-owned/system processes (saved)
  -c, --hide-child     hide child processes (saved)
  -V, --version        print the version
  -h, --help           this help
Short flags combine in any order, e.g. -CS, -Crc, -CD.

Types: {}
Addresses accept decimal or 0x-prefixed hexadecimal.
Offsetmaps come from the offsets.imtheo.lol endpoint family (json, hex.json,
txt, hpp, cs; plus types.json type annotations) and are auto-detected when
loaded. The GUI and interactive mode persist every map you give it between
sessions.",
        env!("CARGO_PKG_VERSION"),
        ramona::daemon::DEFAULT_PORT,
        ValType::ALL
            .iter()
            .map(|t| t.name())
            .collect::<Vec<_>>()
            .join(" ")
    );
    std::process::exit(2);
}

fn parse_addr(s: &str) -> Result<u64, String> {
    value::parse_addr(s)
}

fn parse_type(s: &str) -> Result<ValType, String> {
    ValType::from_name(s).ok_or_else(|| format!("unknown type: {s}"))
}

fn cmd_list() {
    match platform::list_processes() {
        Ok(procs) => {
            println!("{:>7}  NAME", "PID");
            for p in procs {
                println!("{:>7}  {}", p.pid, p.name);
            }
        }
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    }
}

fn cmd_peek(args: &[String]) {
    if args.len() != 3 {
        usage();
    }
    let pid: u32 = args[0].parse().unwrap_or_else(|_| usage());
    let addr = parse_addr(&args[1]).unwrap_or_else(|e| die(e));
    let t = parse_type(&args[2]).unwrap_or_else(|e| die(e));
    let proc = platform::Process::open(pid).unwrap_or_else(|e| die(e));
    peek_print(&proc, addr, t, false).unwrap_or_else(|e| die(e));
}

fn peek_print(
    proc: &platform::Process,
    addr: u64,
    t: ValType,
    verbose: bool,
) -> Result<(), String> {
    let mut buf = vec![0u8; t.size()];
    proc.read(addr, &mut buf)?;
    if verbose {
        println!("address {addr:#x} type {} ({} bytes)", t.name(), t.size());
    }
    let text = value::format(t, &buf);
    println!("{text}");
    let hex: Vec<String> = buf.iter().map(|b| format!("{b:02x}")).collect();
    eprintln!("raw (LE): {}", hex.join(" "));
    Ok(())
}

fn cmd_poke(args: &[String]) {
    if args.len() != 4 {
        usage();
    }
    let pid: u32 = args[0].parse().unwrap_or_else(|_| usage());
    let addr = parse_addr(&args[1]).unwrap_or_else(|e| die(e));
    let t = parse_type(&args[2]).unwrap_or_else(|e| die(e));
    let bytes = value::parse(t, &args[3]).unwrap_or_else(|e| die(e));
    let proc = platform::Process::open(pid).unwrap_or_else(|e| die(e));
    proc.write(addr, &bytes[..t.size()])
        .unwrap_or_else(|e| die(e));
    println!("wrote {} {} to {addr:#x}", args[3], t.name());
}

fn cmd_regions(args: &[String]) {
    if args.len() != 1 {
        usage();
    }
    let pid: u32 = args[0].parse().unwrap_or_else(|_| usage());
    let regions = platform::memory_regions(pid).unwrap_or_else(|e| die(e));
    print_regions(&regions);
}

/// Shared regions table for the CLI and interactive mode.
fn print_regions(regions: &[platform::MemRegion]) {
    println!(
        "{:>18}  {:>18}  {:>9}  {:>4}  NAME",
        "START", "END", "SIZE", "RWX"
    );
    for r in regions {
        println!(
            "{:>18}  {:>18}  {:>9}  {:>4}  {}",
            format!("{:#x}", r.start),
            format!("{:#x}", r.end),
            human_size(r.end - r.start),
            &r.perms[..3.min(r.perms.len())],
            r.name
        );
    }
}

/// 8192 -> "8.0K", 536870912 -> "512.0M".
fn human_size(bytes: u64) -> String {
    const K: u64 = 1024;
    let b = bytes as f64;
    if bytes >= K * K * K {
        format!("{:.1}G", b / ((K * K * K) as f64))
    } else if bytes >= K * K {
        format!("{:.1}M", b / ((K * K) as f64))
    } else if bytes >= K {
        format!("{:.1}K", b / (K as f64))
    } else {
        format!("{bytes}")
    }
}

fn cmd_table(args: &[String]) {
    if args.len() != 4 && args.len() != 5 {
        usage();
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let parsed = parse_table_args(&refs).unwrap_or_else(|e| die(e));
    let proc = platform::Process::open(parsed.pid).unwrap_or_else(|e| die(e));
    print_table(&proc, &parsed, false).unwrap_or_else(|e| die(e));
}

struct TableArgs {
    pid: u32,
    addr: u64,
    t: ValType,
    count: u32,
    stride: u64,
}

fn parse_table_args(args: &[&str]) -> Result<TableArgs, String> {
    Ok(TableArgs {
        pid: args[0]
            .parse()
            .map_err(|_| format!("invalid pid: {}", args[0]))?,
        addr: parse_addr(args[1])?,
        t: parse_type(args[2])?,
        count: args[3]
            .parse()
            .map_err(|_| format!("invalid count: {}", args[3]))?,
        stride: match args.get(4) {
            Some(s) if !s.is_empty() => parse_addr(s)?,
            _ => parse_type(args[2])?.size() as u64,
        },
    })
}

fn print_table(proc: &platform::Process, args: &TableArgs, verbose: bool) -> Result<(), String> {
    println!(
        "{:>14}  {:>4}  {:>20}  RAW (LE)",
        "ADDRESS", "TYPE", "VALUE"
    );
    for i in 0..args.count {
        let addr = args.addr.wrapping_add(args.stride * i as u64);
        let mut buf = [0u8; 8];
        let size = args.t.size();
        let (text, raw) = match proc.read(addr, &mut buf[..size]) {
            Ok(()) => (
                value::format(args.t, &buf),
                buf[..size]
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            Err(e) => {
                if verbose {
                    ("ERROR".to_string(), e)
                } else {
                    ("unreadable".to_string(), "-".to_string())
                }
            }
        };
        println!(
            "{:>14}  {:>4}  {:>20}  {}",
            format!("{addr:#x}"),
            args.t.name(),
            text,
            raw
        );
    }
    if !verbose {
        println!(
            "edit with: ramona poke <pid> <addr> {} <value>",
            args.t.name()
        );
    }
    Ok(())
}

/// Interactive mode (`ramona -C`): an iwctl-style prompt over stdin with
/// line editing, command history, and per-command -h / -v flags.
fn cmd_cli() {
    println!(
        "ramona v{} interactive mode — type 'help' for commands, 'quit' to exit",
        env!("CARGO_PKG_VERSION")
    );
    let state = CliState {
        proc: None,
        attached_name: String::new(),
        children: Vec::new(),
        map: None,
        settings: Settings::load(),
        verbose: false,
    };
    cli_session(state);
}

/// `ramona launch <exe> [args...]`: starts an executable as a child of
/// ramona, attaches to it, and drops into the interactive console. Child
/// processes are ptrace-attachable without elevation.
fn cmd_launch(args: &[String]) {
    if args.is_empty() {
        usage();
    }
    let child = match platform::launch(&args[0], &args[1..]) {
        Ok(c) => c,
        Err(e) => die(e),
    };
    let pid = child.id();
    let name = ramona::app::child_name(pid, &args[0]);
    let proc = platform::Process::open(pid).unwrap_or_else(|e| {
        die(format!(
            "launched pid {pid} ({name}) but attach failed: {e}"
        ))
    });
    println!(
        "launched {} as pid {pid} ({name}) — attached; type 'help' for commands",
        args[0]
    );
    let state = CliState {
        proc: Some(proc),
        attached_name: name.clone(),
        children: vec![ChildEntry {
            pid,
            name,
            child: Some(child),
        }],
        map: None,
        settings: Settings::load(),
        verbose: false,
    };
    cli_session(state);
}

fn cli_session(mut state: CliState) {
    let mut history: Vec<String> = Vec::new();
    loop {
        let Some(line) = lineedit::read_line("[ramona]# ", &mut history) else {
            return;
        };
        if !state.exec(line.trim()) {
            return;
        }
    }
}

/// A process ramona launched; kept so it can be reaped and signalled.
struct ChildEntry {
    pid: u32,
    name: String,
    child: Option<std::process::Child>,
}

struct CliState {
    proc: Option<platform::Process>,
    attached_name: String,
    children: Vec<ChildEntry>,
    map: Option<OffsetMap>,
    settings: Settings,
    verbose: bool,
}

/// Splits trailing -h/--help and -v/--verbose flags from positional args.
fn split_flags<'a>(args: &[&'a str]) -> (Vec<&'a str>, bool, bool) {
    let mut pos = Vec::new();
    let mut help = false;
    let mut verbose = false;
    for arg in args {
        if *arg == "--help" {
            help = true;
        } else if *arg == "--verbose" {
            verbose = true;
        } else if arg.len() > 1 && arg.starts_with('-') {
            for ch in arg[1..].chars() {
                match ch {
                    'h' => help = true,
                    'v' => verbose = true,
                    _ => pos.push(*arg),
                }
            }
        } else {
            pos.push(arg);
        }
    }
    (pos, help, verbose)
}

impl CliState {
    /// Executes one command line; returns false when the session should end.
    fn exec(&mut self, line: &str) -> bool {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let Some(cmd) = parts.first().copied() else {
            return true;
        };
        let (args, help_flag, verbose_flag) = split_flags(&parts[1..]);
        let verbose = self.verbose || verbose_flag;
        if cmd == "help" {
            match args.first() {
                Some(c) => match cmd_usage(c) {
                    Some(u) => println!("{u}"),
                    None => println!("unknown command: {c}"),
                },
                None => cli_help(),
            }
            return true;
        }
        if help_flag {
            match cmd_usage(cmd) {
                Some(u) => println!("{u}"),
                None => println!("unknown command: {cmd} (type 'help')"),
            }
            return true;
        }
        match cmd {
            "quit" | "exit" => return false,
            "?" => cli_help(),
            "status" => {
                match &self.proc {
                    Some(p) => {
                        println!(
                            "attached to pid {} ({}){}",
                            p.pid(),
                            self.attached_name,
                            if p.read_only() { " (read-only)" } else { "" }
                        )
                    }
                    None => println!("not attached"),
                }
                match &self.map {
                    Some(m) => {
                        println!("offsetmap \"{}\" ({} entries)", m.name, m.entries.len())
                    }
                    None => println!("no offsetmap loaded"),
                }
                if verbose {
                    println!(
                        "verbose: exclude_privileged={} exclude_children={} safe_mode={}",
                        self.settings.exclude_privileged,
                        self.settings.exclude_children,
                        self.settings.safe_mode
                    );
                }
            }
            "verbose" => {
                self.verbose = !self.verbose;
                println!("verbose {}", if self.verbose { "on" } else { "off" });
            }
            "list" => match platform::list_processes() {
                Ok(procs) => {
                    let visible = ramona::app::visible_processes(
                        &procs,
                        "",
                        self.settings.effective_exclude_privileged(),
                        self.settings.effective_exclude_children(),
                    );
                    println!("{:>7}  NAME", "PID");
                    for p in &visible {
                        if verbose {
                            println!(
                                "{:>7}  {:<24} ppid {}{}",
                                p.pid,
                                p.name,
                                p.ppid,
                                if p.privileged { "  [root-owned]" } else { "" }
                            );
                        } else {
                            println!("{:>7}  {}", p.pid, p.name);
                        }
                    }
                    let hidden = procs.len() - visible.len();
                    if hidden > 0 {
                        println!(
                            "({hidden} hidden by settings — see 'help list' or the Settings tab)"
                        );
                    }
                }
                Err(e) => println!("error: {e}"),
            },
            "attach" => match args.as_slice() {
                [pid] => match pid.parse::<u32>() {
                    Ok(pid) => match platform::Process::open(pid) {
                        Ok(p) => {
                            let ro = p.read_only();
                            let name =
                                platform::process_name(pid).unwrap_or_else(|| "unknown".into());
                            println!(
                                "attached to pid {pid} ({name}){}",
                                if ro { " (read-only)" } else { "" }
                            );
                            if verbose && ro {
                                println!(
                                    "verbose: opened the process memory without write access; \
                                     poke will fail"
                                );
                            }
                            self.attached_name = name;
                            self.proc = Some(p);
                        }
                        Err(e) => println!("error: {e}"),
                    },
                    Err(_) => println!("error: invalid pid: {pid}"),
                },
                _ => println!("usage: attach <pid>"),
            },
            "detach" => match self.proc.take() {
                Some(p) => {
                    println!("detached from pid {} ({})", p.pid(), self.attached_name);
                }
                None => println!("not attached"),
            },
            "clear" => {
                print!("\x1b[H\x1b[2J");
                let _ = std::io::Write::flush(&mut std::io::stdout());
            }
            "launch" => match args.as_slice() {
                [path, rest @ ..] => {
                    let child_args: Vec<String> = rest.iter().map(|s| (*s).to_string()).collect();
                    match platform::launch(path, &child_args) {
                        Ok(child) => {
                            let pid = child.id();
                            let name = ramona::app::child_name(pid, path);
                            self.children.push(ChildEntry {
                                pid,
                                name: name.clone(),
                                child: Some(child),
                            });
                            println!("launched {path} as pid {pid} ({name})");
                            match platform::Process::open(pid) {
                                Ok(p) => {
                                    let ro = p.read_only();
                                    println!(
                                        "attached to pid {pid} ({name}){}",
                                        if ro { " (read-only)" } else { "" }
                                    );
                                    self.attached_name = name;
                                    self.proc = Some(p);
                                }
                                Err(e) => println!("error: attach failed: {e}"),
                            }
                        }
                        Err(e) => println!("error: {e}"),
                    }
                }
                _ => println!("usage: {}", cmd_usage("launch").unwrap_or_default()),
            },
            "monitored" => {
                for c in self.children.iter_mut() {
                    if let Some(child) = c.child.as_mut() {
                        if let Ok(Some(_)) = child.try_wait() {
                            c.child = None;
                        }
                    }
                }
                match &self.proc {
                    Some(p) => println!(
                        "attached: pid {} ({}){}",
                        p.pid(),
                        self.attached_name,
                        if p.read_only() { " (read-only)" } else { "" }
                    ),
                    None => println!("attached: none"),
                }
                if self.children.is_empty() {
                    println!("launched: none");
                } else {
                    println!("launched (children of ramona):");
                    println!("{:>7}  {:<24} STATE", "PID", "NAME");
                    for c in &self.children {
                        println!(
                            "{:>7}  {:<24} {}",
                            c.pid,
                            c.name,
                            if c.child.is_some() {
                                "running"
                            } else {
                                "exited"
                            }
                        );
                    }
                }
            }
            "kill" | "terminate" => {
                let graceful = cmd == "terminate";
                match args.as_slice() {
                    [pid] => match pid.parse::<u32>() {
                        Ok(pid) => self.kill_cmd(pid, graceful),
                        Err(_) => println!("error: invalid pid: {pid}"),
                    },
                    _ => println!(
                        "usage: {}",
                        cmd_usage(if graceful { "terminate" } else { "kill" }).unwrap_or_default()
                    ),
                }
            }
            "peek" => match (self.proc.as_ref(), args.len()) {
                (Some(p), 1) => match self.resolve_target(args[0]) {
                    Ok((addr, t)) => {
                        if let Err(e) = peek_print(p, addr, t, verbose) {
                            println!("error: {e}");
                        }
                    }
                    Err(e) => println!("error: {e}"),
                },
                (Some(p), 2) => match (parse_addr(args[0]), parse_type(args[1])) {
                    (Ok(addr), Ok(t)) => {
                        if let Err(e) = peek_print(p, addr, t, verbose) {
                            println!("error: {e}");
                        }
                    }
                    (Err(e), _) | (_, Err(e)) => println!("error: {e}"),
                },
                (Some(_), _) => println!("usage: {}", cmd_usage("peek").unwrap_or_default()),
                (None, _) => println!("error: not attached (use: attach <pid>)"),
            },
            "poke" => match (self.proc.as_ref(), args.len()) {
                (Some(p), 2) => match self.resolve_target(args[0]) {
                    Ok((addr, t)) => {
                        if let Err(e) = poke_cmd(p, addr, t, args[1]) {
                            println!("error: {e}");
                        }
                    }
                    Err(e) => println!("error: {e}"),
                },
                (Some(p), 3) => match (parse_addr(args[0]), parse_type(args[1])) {
                    (Ok(addr), Ok(t)) => {
                        if let Err(e) = poke_cmd(p, addr, t, args[2]) {
                            println!("error: {e}");
                        }
                    }
                    (Err(e), _) | (_, Err(e)) => println!("error: {e}"),
                },
                (Some(_), _) => println!("usage: {}", cmd_usage("poke").unwrap_or_default()),
                (None, _) => println!("error: not attached (use: attach <pid>)"),
            },
            "table" => {
                let Some(p) = self.proc.as_ref() else {
                    println!("error: not attached (use: attach <pid>)");
                    return true;
                };
                match self.parse_table_target(&args) {
                    Ok(targs) => {
                        if let Err(e) = print_table(p, &targs, verbose) {
                            println!("error: {e}");
                        }
                    }
                    Err(e) => println!("error: {e}"),
                }
            }
            "map" => match args.as_slice() {
                [path] => match std::fs::read_to_string(path)
                    .map_err(|e| format!("cannot read {path}: {e}"))
                    .and_then(|text| OffsetMap::detect_and_parse(&text))
                {
                    Ok(mut m) => {
                        if m.name.is_empty() {
                            m.name = std::path::Path::new(path)
                                .file_stem()
                                .map(|s| s.to_string_lossy().to_string())
                                .unwrap_or_else(|| "offsetmap".to_string());
                        }
                        let count = m.entries.len();
                        match offsetmap::save_stored(&m) {
                            Ok(()) => println!("loaded and saved offsetmap \"{}\"", m.name),
                            Err(e) => println!("loaded, but not persisted: {e}"),
                        }
                        println!("{count} entries — list them with 'offsets'");
                        self.map = Some(m);
                    }
                    Err(e) => println!("error: {e}"),
                },
                [] => match &self.map {
                    Some(m) => {
                        println!("loaded: \"{}\" ({} entries)", m.name, m.entries.len());
                        let names = offsetmap::list_stored();
                        if names.is_empty() {
                            println!("no stored offsetmaps");
                        } else {
                            println!("stored: {}", names.join(", "));
                        }
                    }
                    None => println!(
                        "no offsetmap loaded — load one with: map <file> \
                         (stored: {})",
                        match offsetmap::list_stored().is_empty() {
                            true => "none".to_string(),
                            false => offsetmap::list_stored().join(", "),
                        }
                    ),
                },
                _ => println!("usage: {}", cmd_usage("map").unwrap_or_default()),
            },
            "regions" => {
                let pid = match args.first().map(|s| s.to_string()) {
                    Some(p) => match p.parse::<u32>() {
                        Ok(pid) => pid,
                        Err(_) => {
                            println!("error: invalid pid: {p}");
                            return true;
                        }
                    },
                    None => match self.proc.as_ref() {
                        Some(p) => p.pid(),
                        None => {
                            println!("error: not attached (attach first or use: regions <pid>)");
                            return true;
                        }
                    },
                };
                match platform::memory_regions(pid) {
                    Ok(regions) => {
                        println!("{} regions of pid {pid}:", regions.len());
                        print_regions(&regions);
                    }
                    Err(e) => println!("error: {e}"),
                }
            }
            "offsets" => match &self.map {
                None => println!("no offsetmap loaded (use: map <file>)"),
                Some(m) => {
                    let filter = args.join(" ").to_lowercase();
                    let mut shown = 0;
                    for e in &m.entries {
                        let label = format!("{}::{}", e.group, e.field);
                        if !filter.is_empty() && !label.to_lowercase().contains(&filter) {
                            continue;
                        }
                        println!("{:<40}  {:#x}  {}", label, e.offset, e.vtype.name());
                        shown += 1;
                    }
                    if shown == 0 {
                        println!("no entries match");
                    }
                }
            },
            "watch" => {
                let Some(p) = self.proc.as_ref() else {
                    println!("error: not attached (use: attach <pid>)");
                    return true;
                };
                if args.is_empty() {
                    println!("usage: {}", cmd_usage("watch").unwrap_or_default());
                    return true;
                }
                let type_arg = args.get(1).copied().and_then(ValType::from_name);
                let resolved = match type_arg {
                    Some(t) => parse_addr(args[0]).map(|a| (a, t)),
                    None => self.resolve_target(args[0]),
                };
                let (addr, t) = match resolved {
                    Ok(x) => x,
                    Err(e) => {
                        println!("error: {e}");
                        return true;
                    }
                };
                let interval = match args.get(if type_arg.is_some() { 2 } else { 1 }) {
                    Some(s) => match s.parse::<f64>() {
                        Ok(v) if (0.1..=60.0).contains(&v) => v,
                        _ => {
                            println!("error: invalid interval {s} (0.1 - 60 seconds)");
                            return true;
                        }
                    },
                    None => 1.0,
                };
                watch_run(p, addr, t, interval);
            }
            other => {
                println!("unknown command: {other} (type 'help')");
            }
        }
        true
    }

    /// Signals a process (SIGTERM when graceful, SIGKILL otherwise).
    /// Safe mode blocks signaling root-owned/system processes. Killing
    /// the attached process also detaches.
    fn kill_cmd(&mut self, pid: u32, graceful: bool) {
        let verb = if graceful { "terminated" } else { "killed" };
        if self.settings.safe_mode {
            if let Ok(procs) = platform::list_processes() {
                if procs.iter().any(|p| p.pid == pid && p.privileged) {
                    println!(
                        "error: safe mode blocks signaling root-owned/system process {pid} \
                         (disable safe mode first)"
                    );
                    return;
                }
            }
        }
        match platform::kill_process(pid, graceful) {
            Ok(()) => {
                if let Some(c) = self.children.iter_mut().find(|c| c.pid == pid) {
                    if let Some(mut child) = c.child.take() {
                        let _ = child.wait();
                    }
                }
                if self.proc.as_ref().map(|p| p.pid()) == Some(pid) {
                    self.proc = None;
                    println!("{verb} pid {pid} ({}) — detached", self.attached_name);
                    self.attached_name.clear();
                } else {
                    println!("{verb} pid {pid}");
                }
            }
            Err(e) => println!("error: {e}"),
        }
    }

    /// Resolves a "Group::Field" offsetmap target to (offset, type).
    fn resolve_target(&self, target: &str) -> Result<(u64, ValType), String> {
        if let Some(map) = &self.map {
            for e in &map.entries {
                if e.group == target || format!("{}::{}", e.group, e.field) == target {
                    return Ok((e.offset, e.vtype));
                }
            }
            return Err(format!(
                "unknown target: {target} (list entries with 'offsets')"
            ));
        }
        Err(format!(
            "unknown target: {target} (load an offsetmap first with: map <file>)"
        ))
    }

    /// Table arguments from either raw addr/type form or a map target.
    fn parse_table_target(&self, args: &[&str]) -> Result<TableArgs, String> {
        match args.len() {
            1 | 2 => {
                let (addr, t) = self.resolve_target(args[0])?;
                let count: u32 = match args.get(1) {
                    Some(s) => s.parse().map_err(|_| format!("invalid count: {s}"))?,
                    None => 16,
                };
                Ok(TableArgs {
                    pid: 0,
                    addr,
                    t,
                    count,
                    stride: t.size() as u64,
                })
            }
            3 | 4 => {
                let mut full: Vec<&str> = vec!["0", args[0], args[1], args[2]];
                if let Some(stride) = args.get(3) {
                    full.push(stride);
                }
                parse_table_args(&full).map(|mut a| {
                    a.pid = 0;
                    a
                })
            }
            _ => Err(format!("usage: {}", cmd_usage("table").unwrap_or_default())),
        }
    }
}

fn cli_help() {
    println!(
        "ramona interactive commands — append -h to any command for its usage, \
         -v for verbose output

  list [-v]        list visible processes (Settings filters apply; -v adds
                   ppid and a [root-owned] marker, and counts hidden ones)
  attach <pid> [-v]
                   attach to a process (its name is shown after the PID);
                   polkit elevation happens automatically when ptrace
                   permissions are missing
  detach           release the attached process (names what was detached)
  status [-v]      attachment state, loaded offsetmap, and with -v the
                   active settings values
  peek <addr> <type> [-v]
                   read one value (types: u8 u16 u32 u64 i8 i16 i32 i64
                   f32 f64); -v also prints the address and byte count
  peek <target> [-v]
                   same, using a \"Group::Field\" name from the loaded map
  poke <addr> <type> <value>
                   write one value (decimal or 0x-prefixed hex)
  poke <target> <value>
                   write through a \"Group::Field\" name from the loaded map
  table <addr> <type> <count> [stride] [-v]
                   live table of <count> addresses like the GUI memory tab;
                   -v shows the underlying error for unreadable addresses
  table <target> [count] [-v]
                   table over a \"Group::Field\" entry (stride = type size)
  map <file>       load an offsetmap file (any supported format), persist
                   it, and target entries by \"Group::Field\"
  map              show the loaded map and the stored offsetmap names
  offsets [filter] list loaded map entries: name, offset, type
  watch <addr> <type> [interval]
                   poll an address until ctrl+C (seconds, default 1)
  watch <target> [interval]
                   poll a \"Group::Field\" entry
  launch <exe> [args...]
                   start an executable as a child of ramona and attach to
                   it (children are attachable without polkit elevation)
  monitored        list the attached process and ramona's launched children
  kill <pid>       force-kill a process (SIGKILL); safe mode blocks
                   root-owned/system targets
  terminate <pid>  politely stop a process (SIGTERM)
  clear            clear the terminal screen
  verbose          toggle verbose mode for all commands
  help [command]   this help, or usage for one command
  quit | exit      leave interactive mode (ctrl+D also works)

Line editing: up/down cycle command history, left/right/home/end move the
cursor, backspace deletes a character, ctrl+backspace or ctrl+w deletes a
word, ctrl+C or esc clears the line, ctrl+D quits."
    );
}

fn cmd_usage(cmd: &str) -> Option<&'static str> {
    match cmd {
        "list" => Some("list [-v]"),
        "attach" => Some("attach <pid> [-v]"),
        "detach" => Some("detach"),
        "status" => Some("status [-v]"),
        "peek" => Some("peek <addr> <type> [-v]  |  peek <Group::Field> [-v]"),
        "poke" => Some("poke <addr> <type> <value>  |  poke <Group::Field> <value>"),
        "table" => {
            Some("table <addr> <type> <count> [stride] [-v]  |  table <Group::Field> [count] [-v]")
        }
        "map" => Some("map <file>  |  map"),
        "offsets" => Some("offsets [filter]"),
        "regions" => Some("regions [pid]"),
        "watch" => Some("watch <addr> <type> [interval]  |  watch <Group::Field> [interval]"),
        "launch" => Some("launch <executable> [args...]"),
        "monitored" => Some("monitored"),
        "kill" => Some("kill <pid>"),
        "terminate" => Some("terminate <pid>"),
        "clear" => Some("clear"),
        "verbose" => Some("verbose"),
        "help" => Some("help [command]"),
        "quit" | "exit" => Some("quit | exit"),
        _ => None,
    }
}

fn poke_cmd(proc: &platform::Process, addr: u64, t: ValType, val: &str) -> Result<(), String> {
    let bytes = value::parse(t, val)?;
    proc.write(addr, &bytes[..t.size()])?;
    println!("wrote {} {} to {addr:#x}", val, t.name());
    Ok(())
}

/// Polls one address until ctrl+C (SIGINT is caught so the terminal and
/// session survive).
fn watch_run(proc: &platform::Process, addr: u64, t: ValType, interval: f64) {
    #[cfg(unix)]
    let prev = unsafe { signal(2, watch_sigint as *const () as usize) };
    println!(
        "watching {addr:#x} ({}) every {interval:.1}s — ctrl+C to stop",
        t.name()
    );
    let mut buf = [0u8; 8];
    let size = t.size();
    let mut stop = false;
    while !stop {
        match proc.read(addr, &mut buf[..size]) {
            Ok(()) => {
                let raw: Vec<String> = buf[..size].iter().map(|b| format!("{b:02x}")).collect();
                println!(
                    "{:>14}  {:>20}  {}",
                    format!("{addr:#x}"),
                    value::format(t, &buf),
                    raw.join(" ")
                );
            }
            Err(e) => println!("{:>14}  unreadable ({e})", format!("{addr:#x}")),
        }
        let end = std::time::Instant::now() + std::time::Duration::from_secs_f64(interval);
        while std::time::Instant::now() < end {
            if WATCH_STOP.swap(false, std::sync::atomic::Ordering::Relaxed) {
                stop = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    #[cfg(unix)]
    unsafe {
        signal(2, prev);
    }
}

static WATCH_STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn watch_sigint(_sig: i32) {
    WATCH_STOP.store(true, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(unix)]
extern "C" {
    fn signal(signum: i32, handler: usize) -> usize;
}

fn die(e: String) -> ! {
    eprintln!("error: {e}");
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_args_default_stride_is_type_size() {
        let a = parse_table_args(&["123", "0x1000", "f32", "16"]).unwrap();
        assert_eq!(a.stride, 4);
        assert_eq!(a.count, 16);
        let b = parse_table_args(&["1", "4096", "u8", "2", "0x10"]).unwrap();
        assert_eq!(b.stride, 0x10);
        assert!(parse_table_args(&["x", "0", "u8", "1"]).is_err());
        assert!(parse_table_args(&["1", "0", "bad", "1"]).is_err());
    }

    #[test]
    fn cli_state_basic_commands() {
        let mut st = CliState {
            proc: None,
            attached_name: String::new(),
            children: Vec::new(),
            map: None,
            settings: Settings::default(),
            verbose: false,
        };
        assert!(st.exec("help"));
        assert!(st.exec("help peek"));
        assert!(st.exec("status"));
        assert!(st.exec("status -v"));
        assert!(st.exec(""));
        assert!(st.exec("totally unknown cmd"));
        assert!(st.exec("peek -h"));
        assert!(st.exec("peek 0x0 u8"));
        assert!(st.exec("poke 0x0 u8 1"));
        assert!(st.exec("table 0x0 u8 4"));
        assert!(st.exec("table 0x0 u8 4 -v"));
        assert!(st.exec("table Bad::Target"));
        assert!(st.exec("map"));
        assert!(st.exec("offsets"));
        assert!(st.exec("verbose"));
        assert!(st.exec("list -h"));
        assert!(st.exec("clear"));
        assert!(st.exec("monitored"));
        assert!(st.exec("monitored -v"));
        assert!(st.exec("launch -h"));
        assert!(st.exec("kill -h"));
        assert!(st.exec("terminate -h"));
        assert!(st.exec("kill abc"));
        assert!(!st.exec("exit"));
        assert!(!st.exec("quit"));
    }

    #[test]
    fn split_flags_extracts_h_and_v() {
        let (pos, h, v) = split_flags(&["0x10", "-v", "u8", "--verbose", "--help"]);
        assert_eq!(pos, vec!["0x10", "u8"]);
        assert!(h);
        assert!(v);
        let (pos, h, v) = split_flags(&["-hv", "x"]);
        assert_eq!(pos, vec!["x"]);
        assert!(h && v);
        let (pos, h, v) = split_flags(&["a", "b"]);
        assert_eq!(pos, vec!["a", "b"]);
        assert!(!h && !v);
    }

    #[test]
    fn resolve_target_needs_map() {
        let st = CliState {
            proc: None,
            attached_name: String::new(),
            children: Vec::new(),
            map: None,
            settings: Settings::default(),
            verbose: false,
        };
        assert!(st.resolve_target("Group::Field").is_err());
    }
}
