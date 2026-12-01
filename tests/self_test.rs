use ramona::platform;
use ramona::value::{self, ValType};

#[test]
fn parse_addr_forms() {
    assert_eq!(value::parse_addr("0xff").unwrap(), 255);
    assert_eq!(value::parse_addr("0X10").unwrap(), 16);
    assert_eq!(value::parse_addr("128").unwrap(), 128);
    assert_eq!(value::parse_addr(" 0x0 ").unwrap(), 0);
    assert!(value::parse_addr("zz").is_err());
}

#[test]
fn value_parse_format_roundtrip() {
    let cases: &[(ValType, &str)] = &[
        (ValType::U8, "42"),
        (ValType::U8, "255"),
        (ValType::U16, "65535"),
        (ValType::U32, "4000000000"),
        (ValType::U64, "12345678901"),
        (ValType::I8, "-128"),
        (ValType::I32, "-100000"),
        (ValType::I64, "-9999999999"),
        (ValType::F32, "3.5"),
        (ValType::F64, "-0.125"),
        (ValType::Bool, "true"),
        (ValType::Bool, "false"),
    ];
    for (t, s) in cases {
        let bytes = value::parse(*t, s).unwrap();
        let out = value::format(*t, &bytes[..t.size()]);
        match t {
            ValType::F32 => assert_eq!(out.parse::<f32>().unwrap(), s.parse::<f32>().unwrap()),
            ValType::F64 => assert_eq!(out.parse::<f64>().unwrap(), s.parse::<f64>().unwrap()),
            ValType::Bool => assert_eq!(out, *s),
            _ => assert_eq!(&out, s, "roundtrip failed for {t:?}"),
        }
    }
}

#[test]
fn value_hex_and_bounds() {
    assert_eq!(
        value::format(ValType::U32, &value::parse(ValType::U32, "0xFF").unwrap()),
        "255"
    );
    assert_eq!(
        value::format(
            ValType::U64,
            &value::parse(ValType::U64, "0xdeadbeef").unwrap()
        ),
        "3735928559"
    );
    assert_eq!(
        value::format(ValType::I8, &value::parse(ValType::I8, "0x7f").unwrap()),
        "127"
    );
    assert!(value::parse(ValType::U8, "256").is_err());
    assert!(value::parse(ValType::I8, "-129").is_err());
    assert!(value::parse(ValType::F32, "abc").is_err());
    assert!(value::parse(ValType::Bool, "maybe").is_err());
}

#[test]
fn value_sizes() {
    assert_eq!(ValType::U8.size(), 1);
    assert_eq!(ValType::F32.size(), 4);
    assert_eq!(ValType::F64.size(), 8);
    assert_eq!(ValType::from_name("u32"), Some(ValType::U32));
    assert_eq!(ValType::from_name("nope"), None);
}

#[test]
fn list_processes_contains_self() {
    let procs = platform::list_processes().unwrap();
    let me = std::process::id();
    assert!(
        procs.iter().any(|p| p.pid == me),
        "own pid {me} missing from list"
    );
}

#[test]
fn read_write_own_memory() {
    let mut secret: u64 = 0x1234_5678_9abc_def0;
    let addr = &mut secret as *mut u64 as u64;
    let proc = platform::Process::open(std::process::id()).unwrap();
    let mut buf = [0u8; 8];
    proc.read(addr, &mut buf).unwrap();
    assert_eq!(buf, 0x1234_5678_9abc_def0u64.to_le_bytes());
    proc.write(addr, &0x0fed_cba9_8765_4321u64.to_le_bytes())
        .unwrap();
    let after = unsafe { std::ptr::read_volatile(&secret) };
    assert_eq!(after, 0x0fed_cba9_8765_4321);
}

#[test]
fn open_bogus_pid_fails() {
    assert!(platform::Process::open(u32::MAX).is_err());
}
