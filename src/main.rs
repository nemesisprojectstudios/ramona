use ramona::platform;
use ramona::value::{self, ValType};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut daemon = false;
    let mut port = ramona::daemon::DEFAULT_PORT;
    let mut rest: Vec<&str> = Vec::new();
    let mut it = args.iter().map(String::as_str);
    while let Some(arg) = it.next() {
        match arg {
            "-D" | "--daemon" => daemon = true,
            "--port" => {
                port = it
                    .next()
                    .and_then(|p| p.parse().ok())
                    .unwrap_or_else(|| die("--port needs a number".to_string()));
            }
            _ => rest.push(arg),
        }
    }
    if daemon {
        if let Err(e) = ramona::daemon::run(port) {
            die(e);
        }
        return;
    }
    match rest.first().copied() {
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
        Some("-C") | Some("--cli") => cmd_cli(),
        Some("cli") => cmd_cli(),
        _ => usage(),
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
  ramona -C|--cli   interactive mode (list/attach/peek/poke/table/detach)

Types: {}
Addresses accept decimal or 0x-prefixed hexadecimal.
Offsetmaps come from the offsets.imtheo.lol endpoint family (json, hex.json,
txt, hpp, cs; plus types.json type annotations) and are auto-detected when
loaded. The GUI persists every map you give it between sessions.",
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

fn cmd_peek(args: &[&str]) {
    if args.len() != 3 {
        usage();
    }
    let pid: u32 = args[0].parse().unwrap_or_else(|_| usage());
    let addr = parse_addr(args[1]).unwrap_or_else(|e| die(e));
    let t = parse_type(args[2]).unwrap_or_else(|e| die(e));
    let proc = platform::Process::open(pid).unwrap_or_else(|e| die(e));
    peek_print(&proc, addr, t).unwrap_or_else(|e| die(e));
}

fn peek_print(proc: &platform::Process, addr: u64, t: ValType) -> Result<(), String> {
    let mut buf = vec![0u8; t.size()];
    proc.read(addr, &mut buf)?;
    let text = value::format(t, &buf);
    println!("{text}");
    let hex: Vec<String> = buf.iter().map(|b| format!("{b:02x}")).collect();
    eprintln!("raw (LE): {}", hex.join(" "));
    Ok(())
}

fn cmd_poke(args: &[&str]) {
    if args.len() != 4 {
        usage();
    }
    let pid: u32 = args[0].parse().unwrap_or_else(|_| usage());
    let addr = parse_addr(args[1]).unwrap_or_else(|e| die(e));
    let t = parse_type(args[2]).unwrap_or_else(|e| die(e));
    let bytes = value::parse(t, args[3]).unwrap_or_else(|e| die(e));
    let proc = platform::Process::open(pid).unwrap_or_else(|e| die(e));
    proc.write(addr, &bytes[..t.size()])
        .unwrap_or_else(|e| die(e));
    println!("wrote {} {} to {addr:#x}", args[3], t.name());
}

fn cmd_table(args: &[&str]) {
    if args.len() != 4 && args.len() != 5 {
        usage();
    }
    let parsed = parse_table_args(args).unwrap_or_else(|e| die(e));
    let proc = platform::Process::open(parsed.pid).unwrap_or_else(|e| die(e));
    print_table(&proc, &parsed).unwrap_or_else(|e| die(e));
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
            Some(s) => parse_addr(s)?,
            None => parse_type(args[2])?.size() as u64,
        },
    })
}

fn print_table(proc: &platform::Process, args: &TableArgs) -> Result<(), String> {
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
            Err(_) => ("unreadable".to_string(), "-".to_string()),
        };
        println!(
            "{:>14}  {:>4}  {:>20}  {}",
            format!("{addr:#x}"),
            args.t.name(),
            text,
            raw
        );
    }
    println!(
        "edit with: ramona poke <pid> <addr> {} <value>",
        args.t.name()
    );
    Ok(())
}

/// Interactive mode (`ramona -C`): an iwctl-style prompt over stdin.
fn cmd_cli() {
    println!(
        "ramona v{} interactive mode — type 'help' for commands, 'quit' to exit",
        env!("CARGO_PKG_VERSION")
    );
    let mut state = CliState { proc: None };
    let stdin = std::io::stdin();
    loop {
        print!("[ramona]# ");
        if std::io::Write::flush(&mut std::io::stdout()).is_err() {
            return;
        }
        let mut line = String::new();
        match stdin.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if !state.exec(line.trim()) {
            return;
        }
    }
}

struct CliState {
    proc: Option<platform::Process>,
}

impl CliState {
    /// Executes one command line; returns false when the session should end.
    fn exec(&mut self, line: &str) -> bool {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let Some(cmd) = parts.first().copied() else {
            return true;
        };
        let args = &parts[1..];
        match cmd {
            "quit" | "exit" => return false,
            "help" | "?" => cli_help(),
            "status" => match &self.proc {
                Some(p) => println!("attached to pid {}", p.pid()),
                None => println!("not attached"),
            },
            "list" => match platform::list_processes() {
                Ok(procs) => {
                    println!("{:>7}  NAME", "PID");
                    for p in procs {
                        println!("{:>7}  {}", p.pid, p.name);
                    }
                }
                Err(e) => println!("error: {e}"),
            },
            "attach" => {
                if args.len() != 1 {
                    println!("usage: attach <pid>");
                } else {
                    match args[0].parse::<u32>() {
                        Ok(pid) => match platform::Process::open(pid) {
                            Ok(p) => {
                                println!("attached to pid {pid}");
                                self.proc = Some(p);
                            }
                            Err(e) => println!("error: {e}"),
                        },
                        Err(_) => println!("error: invalid pid {}", args[0]),
                    }
                }
            }
            "detach" => {
                self.proc = None;
                println!("detached");
            }
            "peek" => match (self.proc.as_ref(), args) {
                (Some(p), [addr, ty]) => {
                    if let Err(e) = peek_cmd(p, addr, ty) {
                        println!("error: {e}");
                    }
                }
                (None, _) => println!("error: not attached (use: attach <pid>)"),
                _ => println!("usage: peek <addr> <type>"),
            },
            "poke" => match (self.proc.as_ref(), args) {
                (Some(p), [addr, ty, val]) => {
                    if let Err(e) = poke_cmd(p, addr, ty, val) {
                        println!("error: {e}");
                    }
                }
                (None, _) => println!("error: not attached (use: attach <pid>)"),
                _ => println!("usage: poke <addr> <type> <value>"),
            },
            "table" => match (self.proc.as_ref(), args) {
                (Some(p), [addr, ty, count, stride]) => {
                    if let Err(e) = table_cmd(p, addr, ty, count, Some(stride)) {
                        println!("error: {e}");
                    }
                }
                (Some(p), [addr, ty, count]) => {
                    if let Err(e) = table_cmd(p, addr, ty, count, None) {
                        println!("error: {e}");
                    }
                }
                (None, _) => println!("error: not attached (use: attach <pid>)"),
                _ => println!("usage: table <addr> <type> <count> [stride]"),
            },
            other => {
                println!("unknown command: {other} (type 'help')");
            }
        }
        true
    }
}

fn cli_help() {
    println!(
        "list                        show running processes\n\
         attach <pid>                attach to a process\n\
         detach                      release the attached process\n\
         status                      show attachment state\n\
         peek <addr> <type>          read a value\n\
         poke <addr> <type> <value>  write a value\n\
         table <addr> <type> <count> [stride]\n\
                                     live table of values, like the GUI\n\
         quit | exit                 leave interactive mode"
    );
}

fn peek_cmd(proc: &platform::Process, addr: &str, ty: &str) -> Result<(), String> {
    peek_print(proc, parse_addr(addr)?, parse_type(ty)?)
}

fn poke_cmd(proc: &platform::Process, addr: &str, ty: &str, val: &str) -> Result<(), String> {
    let t = parse_type(ty)?;
    let bytes = value::parse(t, val)?;
    let addr = parse_addr(addr)?;
    proc.write(addr, &bytes[..t.size()])?;
    println!("wrote {} {} to {addr:#x}", val, t.name());
    Ok(())
}

fn table_cmd(
    proc: &platform::Process,
    addr: &str,
    ty: &str,
    count: &str,
    stride: Option<&str>,
) -> Result<(), String> {
    let default_stride = parse_type(ty)?.size().to_string();
    let args = parse_table_args(&["0", addr, ty, count, stride.unwrap_or(&default_stride)])?;
    print_table(proc, &args)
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
        let mut st = CliState { proc: None };
        assert!(st.exec("help"));
        assert!(st.exec("status"));
        assert!(st.exec(""));
        assert!(st.exec("totally unknown cmd"));
        assert!(st.exec("peek 0x0 u8"));
        assert!(st.exec("poke 0x0 u8 1"));
        assert!(st.exec("table 0x0 u8 4"));
        assert!(!st.exec("exit"));
        assert!(!st.exec("quit"));
    }
}
