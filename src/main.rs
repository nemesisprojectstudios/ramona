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
    let mut buf = vec![0u8; t.size()];
    proc.read(addr, &mut buf).unwrap_or_else(|e| die(e));
    let text = value::format(t, &buf);
    println!("{text}");
    let hex: Vec<String> = buf.iter().map(|b| format!("{b:02x}")).collect();
    eprintln!("raw (LE): {}", hex.join(" "));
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

fn die(e: String) -> ! {
    eprintln!("error: {e}");
    std::process::exit(1);
}
