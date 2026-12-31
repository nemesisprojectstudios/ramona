use ramona::lineedit;
use ramona::offsetmap::{self, OffsetMap};
use ramona::platform;
use ramona::settings::Settings;
use ramona::value::{self, ValType, ValueFmt};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut daemon = false;
    let mut stdio = false;
    let mut cli = false;
    let mut port = ramona::daemon::DEFAULT_PORT;
    let mut flags = CliFlags::default();
    let mut help = false;
    let mut version = false;
    let mut rest: Vec<String> = Vec::new();
    let mut right: Option<u32> = None;
    let mut it = args.iter().map(String::as_str);
    while let Some(arg) = it.next() {
        // Behind a command that opens a process, -r is --right.
        if RIGHT_FLAGS.contains(&arg) && takes_right(&rest) {
            let mask = it.next().unwrap_or_else(|| die(RIGHT_MISSING.to_string()));
            right = Some(value::parse_right(mask).unwrap_or_else(|e| die(e)));
            continue;
        }
        if arg == "--" {
            rest.extend(it.by_ref().map(String::from));
            break;
        }
        if let Some(long) = arg.strip_prefix("--") {
            match long {
                "daemon" => daemon = true,
                "stdio" => stdio = true,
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
                "right" => {
                    die("--right belongs behind peek, poke, table, regions or launch".to_string())
                }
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
            // poke and conv own their flag parsing (the value format flags
            // -h/-d and the conv source aliases are not global options), so
            // everything after these subcommands stays raw for them.
            if arg == "poke" || arg == "conv" {
                rest.extend(it.by_ref().map(String::from));
                break;
            }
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
    if daemon && stdio {
        ramona::daemon::serve_stdio();
        return;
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
        Some("peek") => cmd_peek(&rest[1..], right),
        Some("poke") => cmd_poke(&rest[1..]),
        Some("conv") => cmd_conv(&rest[1..]),
        Some("table") => cmd_table(&rest[1..], right),
        Some("regions") => cmd_regions(&rest[1..], right),
        Some("launch") => cmd_launch(&rest[1..], right),
        Some("-C") | Some("--cli") | Some("cli") => cmd_cli(),
        _ => usage(),
    }
}

const RIGHT_FLAGS: [&str; 2] = ["-r", "--right"];
const RIGHT_MISSING: &str = "-r/--right needs a value, e.g. 0x1438";

/// Whether -r may follow. `launch` takes it before the program only: later
/// flags are not about opening. `poke` parses its own flags.
fn takes_right(rest: &[String]) -> bool {
    match rest.first().map(String::as_str) {
        Some("peek" | "table" | "regions") => true,
        Some("launch") => rest.len() == 1,
        _ => false,
    }
}

/// Removes `-r <mask>` from the arguments and returns the mask.
fn take_right<T: AsRef<str>>(args: &mut Vec<T>) -> Result<Option<u32>, String> {
    let Some(at) = args.iter().position(|a| RIGHT_FLAGS.contains(&a.as_ref())) else {
        return Ok(None);
    };
    let mask = args.get(at + 1).ok_or(RIGHT_MISSING)?;
    let right = value::parse_right(mask.as_ref())?;
    args.drain(at..at + 2);
    Ok(Some(right))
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
  ramona poke <pid> <addr> <type> [-h|-d] <value>
                    write a value; -h/--hex (default) = raw little-endian
                    bytes (\"16 22 4B A1\"), -d/--dec = decimal
  ramona conv -f|--from bin|dec|hex <value>
                    print a number's decimal, hexadecimal and binary forms
  ramona table <pid> <addr> <type> <count> [stride]
                    live table of values at <count> addresses, like the GUI
  ramona regions <pid>
                    list the readable/writable memory ranges of the process
  ramona launch <exe> [args...]
                    start an executable as a child of ramona, attach to it,
                    and open the interactive console (no elevation needed)
  ramona -C|--cli [flags]
                    interactive mode (list/attach/peek/poke/table/map/watch/conv)

Options:
  -C, --cli            interactive mode
  -D, --daemon         daemon mode (--port N, or --stdio for stdin/stdout)
  -S, --safe-mode      enable safe mode (locks process filters ON, saved)
  -r, --show-rootowned show root-owned/system processes (saved)
  -c, --hide-child     hide child processes (saved)
  -V, --version        print the version
  -h, --help           this help
Short flags combine in any order, e.g. -CS, -Crc, -CD.

Windows only, behind peek, poke, table, regions, and before the program of launch:
  -r, --right <mask>   ask OpenProcess for exactly these access rights
                       (default 0x1438)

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

/// Strips one pair of matching surrounding quotes; interactive input is
/// whitespace-split without shell processing, so shell-style quoted
/// values keep their quote characters.
fn strip_quotes(s: &str) -> &str {
    for q in ['"', '\''] {
        if s.len() >= 2 && s.starts_with(q) && s.ends_with(q) {
            return &s[1..s.len() - 1];
        }
    }
    s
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

fn cmd_peek(args: &[String], right: Option<u32>) {
    if args.len() != 3 {
        usage();
    }
    let pid: u32 = args[0].parse().unwrap_or_else(|_| usage());
    let addr = parse_addr(&args[1]).unwrap_or_else(|e| die(e));
    let t = parse_type(&args[2]).unwrap_or_else(|e| die(e));
    let proc = platform::Process::open_with(pid, right).unwrap_or_else(|e| die(e));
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
    match value_hex(t, &buf) {
        Some(hex) => println!("value ({}): {text} ({hex})", t.name()),
        None => println!("value ({}): {text}", t.name()),
    }
    let raw: Vec<String> = buf.iter().map(|b| format!("{b:02x}")).collect();
    eprintln!("raw (LE): {} (LSB first)", raw.join(" "));
    Ok(())
}

/// The numeric hex of an integer value (MSB first) — the form `conv`
/// converts. Distinguishes it from the RAW (LE) column, whose bytes are
/// in memory order (LSB first for little-endian targets).
fn value_hex(t: ValType, bytes: &[u8]) -> Option<String> {
    let u = |n: usize| -> u64 {
        let mut b = [0u8; 8];
        b[..n].copy_from_slice(&bytes[..n]);
        u64::from_le_bytes(b)
    };
    match t {
        ValType::U8 | ValType::I8 => Some(format!("{:#04x}", bytes[0])),
        ValType::U16 | ValType::I16 => Some(format!("{:#06x}", u(2) as u16)),
        ValType::U32 | ValType::I32 => Some(format!("{:#010x}", u(4) as u32)),
        ValType::U64 | ValType::I64 => Some(format!("{:#x}", u(8))),
        _ => None,
    }
}

fn cmd_poke(args: &[String]) {
    let mut args = args.to_vec();
    let right = take_right(&mut args).unwrap_or_else(|e| die(e));
    let mut fmt: Option<ValueFmt> = None;
    let mut pos: Vec<&str> = Vec::new();
    for arg in &args {
        let flag = match arg.as_str() {
            "--hex" => Some(ValueFmt::Hex),
            "--dec" => Some(ValueFmt::Dec),
            "--help" => usage(),
            _ if arg.len() > 1 && arg.starts_with('-') => {
                for ch in arg[1..].chars() {
                    match ch {
                        'h' | 'd' => {
                            let f = if ch == 'h' {
                                ValueFmt::Hex
                            } else {
                                ValueFmt::Dec
                            };
                            if fmt.replace(f).is_some() {
                                die("value format given twice (-h and -d)".to_string());
                            }
                        }
                        _ => usage(),
                    }
                }
                None
            }
            _ => {
                pos.push(arg);
                None
            }
        };
        if let Some(f) = flag {
            if fmt.replace(f).is_some() {
                die("value format given twice (-h and -d)".to_string());
            }
        }
    }
    let fmt = fmt.unwrap_or(ValueFmt::Hex);
    if pos.len() < 4 {
        usage();
    }
    let pid: u32 = pos[0].parse().unwrap_or_else(|_| usage());
    let addr = parse_addr(pos[1]).unwrap_or_else(|e| die(e));
    let t = parse_type(pos[2]).unwrap_or_else(|e| die(e));
    let joined = pos[3..].join("");
    let text = strip_quotes(&joined);
    let bytes = fmt.parse_value(t, text).unwrap_or_else(|e| die(e));
    let proc = platform::Process::open_with(pid, right).unwrap_or_else(|e| die(e));
    proc.write(addr, &bytes[..t.size()])
        .unwrap_or_else(|e| die(e));
    println!("wrote {} {} to {addr:#x}", text, t.name());
}

/// Number base converter: `conv -f|--from|-s|--source bin|dec|hex <value>`
/// prints the same number in all three bases (the value is an unsigned
/// 64-bit integer; whitespace in it is ignored).
fn cmd_conv(args: &[String]) {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    match conv_text(&refs) {
        Ok(text) => println!("{text}"),
        Err(e) => die(e),
    }
}

/// Shared conv implementation for the top-level command and the
/// interactive command; returns the formatted output block.
fn conv_text(args: &[&str]) -> Result<String, String> {
    const ALIASES: [&str; 4] = ["-f", "-s", "--from", "--source"];
    let mut src: Option<&str> = None;
    let mut rest: Vec<&str> = Vec::new();
    let mut it = args.iter().copied();
    while let Some(arg) = it.next() {
        if ALIASES.contains(&arg) {
            if src.is_some() {
                return Err("conv: source format given twice".to_string());
            }
            src = Some(
                it.next()
                    .ok_or_else(|| "conv: missing source format (bin|dec|hex)".to_string())?,
            );
        } else {
            rest.push(arg);
        }
    }
    let src = src
        .ok_or("conv: missing source format (use: conv -f|--from bin|dec|hex <value>)")?
        .to_ascii_lowercase();
    let radix = match src.as_str() {
        "bin" => 2u32,
        "dec" => 10,
        "hex" => 16,
        _ => {
            return Err(format!(
                "conv: unknown source format: {src} (use bin, dec or hex)"
            ))
        }
    };
    let digits: String = rest.join("");
    if digits.is_empty() {
        return Err("conv: missing value".to_string());
    }
    let valid = match radix {
        2 => digits.bytes().all(|b| b == b'0' || b == b'1'),
        10 => digits.bytes().all(|b| b.is_ascii_digit()),
        _ => digits.bytes().all(|b| b.is_ascii_hexdigit()),
    };
    if !valid {
        return Err(format!(
            "conv: invalid {} value: \"{digits}\"",
            match radix {
                2 => "binary",
                10 => "decimal",
                _ => "hexadecimal",
            }
        ));
    }
    let value = u64::from_str_radix(&digits, radix)
        .map_err(|_| format!("conv: value too large (max 64-bit): \"{digits}\""))?;
    Ok(format!(
        "-> decimal: {value}\n-> hexadecimal: {value:X}\n-> binary: {value:b}"
    ))
}

fn cmd_regions(args: &[String], right: Option<u32>) {
    if args.len() != 1 {
        usage();
    }
    let pid: u32 = args[0].parse().unwrap_or_else(|_| usage());
    // Open through the platform so elevation (polkit) kicks in for
    // root-owned targets instead of failing on the maps file.
    let proc = platform::Process::open_with(pid, right).unwrap_or_else(|e| die(e));
    let regions = proc.regions().unwrap_or_else(|e| die(e));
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

fn cmd_table(args: &[String], right: Option<u32>) {
    if args.len() != 4 && args.len() != 5 {
        usage();
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let parsed = parse_table_args(&refs).unwrap_or_else(|e| die(e));
    let proc = platform::Process::open_with(parsed.pid, right).unwrap_or_else(|e| die(e));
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
            "edit with: ramona poke <pid> <addr> {} -d <value>  (-h = raw LE bytes)",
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
fn cmd_launch(args: &[String], right: Option<u32>) {
    if args.is_empty() {
        usage();
    }
    let child = match platform::launch(&args[0], &args[1..]) {
        Ok(c) => c,
        Err(e) => die(e),
    };
    let pid = child.id();
    let name = ramona::app::child_name(pid, &args[0]);
    let proc = platform::Process::open_with(pid, right).unwrap_or_else(|e| {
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
        if cmd == "poke" {
            return self.exec_poke(&parts[1..]);
        }
        if cmd == "conv" {
            return match conv_text(&parts[1..]) {
                Ok(text) => {
                    println!("{text}");
                    true
                }
                Err(e) => {
                    println!("error: {e}");
                    true
                }
            };
        }
        let mut parts = parts;
        let mut right = None;
        // What follows the program of `launch` is for that program.
        let opens = match cmd {
            "attach" | "regions" => true,
            "launch" => parts.get(1).is_some_and(|a| RIGHT_FLAGS.contains(a)),
            _ => false,
        };
        if opens {
            match take_right(&mut parts) {
                Ok(r) => right = r,
                Err(e) => {
                    println!("error: {e}");
                    return true;
                }
            }
        }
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
                    Ok(pid) => match platform::Process::open_with(pid, right) {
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
                _ => println!("usage: {}", cmd_usage("attach").unwrap_or_default()),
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
                            match platform::Process::open_with(pid, right) {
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
                let requested = args.first().and_then(|s| s.parse::<u32>().ok());
                let attached = self.proc.as_ref();
                let result = match (requested, attached) {
                    (None, Some(p)) => p.regions().map(|r| (r, p.pid())),
                    (None, None) => {
                        println!("error: not attached (attach first or use: regions <pid>)");
                        return true;
                    }
                    (Some(pid), Some(p)) if p.pid() == pid && right.is_none() => {
                        p.regions().map(|r| (r, pid))
                    }
                    (Some(pid), _) => match platform::Process::open_with(pid, right) {
                        Ok(p) => p.regions().map(|r| (r, pid)),
                        Err(e) => {
                            println!("error: {e}");
                            return true;
                        }
                    },
                };
                match result {
                    Ok((regions, pid)) => {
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
    /// The poke command parses its own flags because -h/--hex selects the
    /// raw LE byte format here and cannot mean help: help is `help poke`
    /// or the long --help, -d/--dec selects decimal, hex is the default.
    /// Both addressing forms are kept: by raw address + type and through a
    /// "Group::Field" target from the loaded map. Whitespace inside the
    /// value is ignored, so unquoted multi-word values work.
    fn exec_poke(&self, args: &[&str]) -> bool {
        let mut fmt: Option<ValueFmt> = None;
        let mut verbose = self.verbose;
        let mut help = false;
        let mut pos: Vec<&str> = Vec::new();
        for arg in args {
            let flag = match *arg {
                "--hex" => Some(ValueFmt::Hex),
                "--dec" => Some(ValueFmt::Dec),
                "--help" => {
                    help = true;
                    None
                }
                "--verbose" => {
                    verbose = true;
                    None
                }
                _ if arg.len() > 1 && arg.starts_with('-') => {
                    for ch in arg[1..].chars() {
                        match ch {
                            'h' | 'd' => {
                                let f = if ch == 'h' {
                                    ValueFmt::Hex
                                } else {
                                    ValueFmt::Dec
                                };
                                if fmt.replace(f).is_some() {
                                    println!("error: value format given twice (-h and -d)");
                                    return true;
                                }
                            }
                            'v' => verbose = true,
                            _ => pos.push(arg),
                        }
                    }
                    None
                }
                _ => {
                    pos.push(arg);
                    None
                }
            };
            if let Some(f) = flag {
                if fmt.replace(f).is_some() {
                    println!("error: value format given twice (-h and -d)");
                    return true;
                }
            }
        }
        if help {
            println!("usage: {}", cmd_usage("poke").unwrap_or_default());
            return true;
        }
        let Some(p) = self.proc.as_ref() else {
            println!("error: not attached (use: attach <pid>)");
            return true;
        };
        let (resolved, value) = if pos.len() >= 3 && ValType::from_name(pos[1]).is_some() {
            (
                parse_addr(pos[0]).map(|a| (a, ValType::from_name(pos[1]).unwrap_or(ValType::U64))),
                strip_quotes(&pos[2..].join(" ")).to_string(),
            )
        } else if pos.len() >= 2 {
            let joined = pos[1..].join(" ");
            (
                self.resolve_target(pos[0]),
                strip_quotes(&joined).to_string(),
            )
        } else {
            println!("usage: {}", cmd_usage("poke").unwrap_or_default());
            return true;
        };
        match resolved {
            Ok((addr, t)) => {
                if let Err(e) = poke_cmd(p, addr, t, &value, fmt.unwrap_or(ValueFmt::Hex), verbose)
                {
                    println!("error: {e}");
                }
            }
            Err(e) => println!("error: {e}"),
        }
        true
    }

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
  poke <addr> <type> [-h|-d] <value>
                   write one value; the format is chosen explicitly, no
                   auto detection: -h/--hex (default) = raw little-endian
                   bytes exactly as the RAW (LE) columns show them
                   (\"16 22 4B A1\"), -d/--dec = decimal; spaces in the
                   value are ignored
  poke <target> [-h|-d] <value>
                   write through a \"Group::Field\" name from the loaded map
  conv -f|-s|--from|--source bin|dec|hex <value>
                   convert a plain number between bases: prints its
                   decimal, hexadecimal and binary forms (unsigned 64-bit;
                   hex digits are MSB first — NOT the RAW (LE) memory byte
                   order: a u16 value of 3884 is hex F2C but raw LE 2c 0f)
  table <addr> <type> <count> [stride] [-v]
                   live table of <count> addresses like the GUI memory tab;
                   -v shows the underlying error for unreadable addresses
  table <target> [count] [-v]
                   table over a \"Group::Field\" entry (stride = type size)
  map <file>       load an offsetmap file (any supported format), persist
                   it, and target entries by \"Group::Field\"
  map              show the loaded map and the stored offsetmap names
  offsets [filter] list loaded map entries: name, offset, type
  regions [pid]    list the memory ranges of the attached process (or of
                   <pid>): start, end, size, permissions, backing file;
                   the GUI Memory tab browses the same ranges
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
        "attach" => Some("attach <pid> [-r <mask>] [-v]"),
        "detach" => Some("detach"),
        "status" => Some("status [-v]"),
        "peek" => Some("peek <addr> <type> [-v]  |  peek <Group::Field> [-v]"),
        "poke" => Some(
            "poke <addr> <type> [-h|-d] <value>  |  poke <Group::Field> [-h|-d] <value>\n  value format: -h/--hex = raw LE bytes (default), -d/--dec = decimal"
        ),
        "conv" => Some("conv -f|-s|--from|--source bin|dec|hex <value>"),
        "table" => {
            Some("table <addr> <type> <count> [stride] [-v]  |  table <Group::Field> [count] [-v]")
        }
        "map" => Some("map <file>  |  map"),
        "offsets" => Some("offsets [filter]"),
        "regions" => Some("regions [pid [-r <mask>]]"),
        "watch" => Some("watch <addr> <type> [interval]  |  watch <Group::Field> [interval]"),
        "launch" => Some("launch [-r <mask>] <executable> [args...]"),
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

fn poke_cmd(
    proc: &platform::Process,
    addr: u64,
    t: ValType,
    val: &str,
    fmt: ValueFmt,
    verbose: bool,
) -> Result<(), String> {
    let bytes = fmt.parse_value(t, val)?;
    let compact: String = val.split_whitespace().collect();
    if verbose {
        let raw: Vec<String> = bytes[..t.size()]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        eprintln!(
            "verbose: writing {} bytes of {} to {addr:#x}: {}",
            t.size(),
            t.name(),
            raw.join(" ")
        );
    }
    proc.write(addr, &bytes[..t.size()])?;
    println!("wrote {compact} {} to {addr:#x}", t.name());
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
    println!("{:>14}  {:>20}  RAW (LE)", "ADDRESS", "VALUE");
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
    fn value_hex_matches_conv_for_integers() {
        let bytes = 3884u16.to_le_bytes();
        assert_eq!(value_hex(ValType::U16, &bytes).unwrap(), "0x0f2c");
        let bytes = [0x2c, 0x0f, 0, 0];
        assert_eq!(value_hex(ValType::U32, &bytes).unwrap(), "0x00000f2c");
        let bytes = (-100i16).to_le_bytes();
        assert_eq!(value_hex(ValType::I16, &bytes).unwrap(), "0xff9c");
        assert_eq!(value_hex(ValType::F32, &98.5f32.to_le_bytes()), None);
        assert_eq!(value_hex(ValType::Bool, &[1]), None);
    }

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
    fn right_is_taken_from_the_arguments() {
        let mut args = vec!["12", "-r", "0x38", "0x10", "u8"];
        assert_eq!(take_right(&mut args), Ok(Some(0x38)));
        assert_eq!(args, ["12", "0x10", "u8"]);
        assert_eq!(take_right(&mut args), Ok(None));
        assert_eq!(take_right(&mut vec!["--right", "56"]), Ok(Some(56)));
        assert!(take_right(&mut vec!["1", "-r"]).is_err());
        assert!(take_right(&mut vec!["-r", "0x100000000"]).is_err());
        let rest = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        assert!(takes_right(&rest(&["peek", "1"])));
        assert!(takes_right(&rest(&["launch"])));
        assert!(!takes_right(&rest(&["launch", "game"])));
        assert!(!takes_right(&[]));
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
