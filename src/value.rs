//! Scalar value types used in the memory table and offsetmaps.
//!
//! Bytes are always stored little-endian in a fixed 8-byte buffer,
//! matching the largest supported scalar (u64/i64/f64).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValType {
    U8,
    U16,
    U32,
    U64,
    I8,
    I16,
    I32,
    I64,
    F32,
    F64,
    Bool,
}

impl ValType {
    pub const ALL: [ValType; 11] = [
        ValType::U8,
        ValType::U16,
        ValType::U32,
        ValType::U64,
        ValType::I8,
        ValType::I16,
        ValType::I32,
        ValType::I64,
        ValType::F32,
        ValType::F64,
        ValType::Bool,
    ];

    pub fn size(self) -> usize {
        match self {
            ValType::U8 | ValType::I8 | ValType::Bool => 1,
            ValType::U16 | ValType::I16 => 2,
            ValType::U32 | ValType::I32 | ValType::F32 => 4,
            ValType::U64 | ValType::I64 | ValType::F64 => 8,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ValType::U8 => "u8",
            ValType::U16 => "u16",
            ValType::U32 => "u32",
            ValType::U64 => "u64",
            ValType::I8 => "i8",
            ValType::I16 => "i16",
            ValType::I32 => "i32",
            ValType::I64 => "i64",
            ValType::F32 => "f32",
            ValType::F64 => "f64",
            ValType::Bool => "bool",
        }
    }

    pub fn from_name(s: &str) -> Option<ValType> {
        ValType::ALL.iter().copied().find(|t| t.name() == s)
    }
}

/// Parses an address in decimal or `0x`-prefixed hexadecimal form.
pub fn parse_addr(s: &str) -> Result<u64, String> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).map_err(|_| format!("invalid address: {s}"))
    } else {
        s.parse().map_err(|_| format!("invalid address: {s}"))
    }
}

fn parse_int<T: std::str::FromStr>(
    s: &str,
    radix_parse: fn(&str, u32) -> Result<T, T::Err>,
) -> Result<T, String> {
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        radix_parse(hex, 16).map_err(|_| format!("invalid number: {s}"))
    } else {
        s.parse().map_err(|_| format!("invalid number: {s}"))
    }
}

fn pad<const N: usize>(bytes: [u8; N]) -> [u8; 8] {
    let mut out = [0u8; 8];
    out[..N].copy_from_slice(&bytes);
    out
}

/// Parses a user-supplied string into little-endian bytes of type `t`.
/// Integers accept decimal or `0x`-prefixed hexadecimal.
pub fn parse(t: ValType, s: &str) -> Result<[u8; 8], String> {
    let s = s.trim();
    Ok(match t {
        ValType::U8 => pad(parse_int::<u8>(s, u8::from_str_radix)?.to_le_bytes()),
        ValType::U16 => pad(parse_int::<u16>(s, u16::from_str_radix)?.to_le_bytes()),
        ValType::U32 => pad(parse_int::<u32>(s, u32::from_str_radix)?.to_le_bytes()),
        ValType::U64 => pad(parse_int::<u64>(s, u64::from_str_radix)?.to_le_bytes()),
        ValType::I8 => pad(parse_int::<i8>(s, i8::from_str_radix)?.to_le_bytes()),
        ValType::I16 => pad(parse_int::<i16>(s, i16::from_str_radix)?.to_le_bytes()),
        ValType::I32 => pad(parse_int::<i32>(s, i32::from_str_radix)?.to_le_bytes()),
        ValType::I64 => pad(parse_int::<i64>(s, i64::from_str_radix)?.to_le_bytes()),
        ValType::F32 => pad(s
            .parse::<f32>()
            .map_err(|_| format!("invalid number: {s}"))?
            .to_le_bytes()),
        ValType::F64 => pad(s
            .parse::<f64>()
            .map_err(|_| format!("invalid number: {s}"))?
            .to_le_bytes()),
        ValType::Bool => match s {
            "true" | "1" => pad([1u8]),
            "false" | "0" => pad([0u8]),
            _ => return Err(format!("invalid bool: {s} (use true/false/0/1)")),
        },
    })
}

/// Formats little-endian bytes of type `t` for display.
pub fn format(t: ValType, bytes: &[u8]) -> String {
    let take = |n: usize| -> Vec<u8> { bytes[..n].to_vec() };
    match t {
        ValType::U8 => u8::from_le_bytes(take(1).try_into().unwrap()).to_string(),
        ValType::U16 => u16::from_le_bytes(take(2).try_into().unwrap()).to_string(),
        ValType::U32 => u32::from_le_bytes(take(4).try_into().unwrap()).to_string(),
        ValType::U64 => u64::from_le_bytes(take(8).try_into().unwrap()).to_string(),
        ValType::I8 => i8::from_le_bytes(take(1).try_into().unwrap()).to_string(),
        ValType::I16 => i16::from_le_bytes(take(2).try_into().unwrap()).to_string(),
        ValType::I32 => i32::from_le_bytes(take(4).try_into().unwrap()).to_string(),
        ValType::I64 => i64::from_le_bytes(take(8).try_into().unwrap()).to_string(),
        ValType::F32 => f32::from_le_bytes(take(4).try_into().unwrap()).to_string(),
        ValType::F64 => f64::from_le_bytes(take(8).try_into().unwrap()).to_string(),
        ValType::Bool => {
            if bytes[0] != 0 {
                "true".to_string()
            } else {
                "false".to_string()
            }
        }
    }
}
