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

/// The exact OpenProcess access mask on Windows, decimal or 0x-prefixed.
pub fn parse_right(s: &str) -> Result<u32, String> {
    parse_addr(s)
        .ok()
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| format!("invalid access right: {s} (32-bit number, e.g. 0x1438)"))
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

/// The input format of a poke value, chosen explicitly with -h/--hex or
/// -d/--dec (there is no auto detection; unspecified means hex).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueFmt {
    Hex,
    Dec,
}

impl ValueFmt {
    pub fn from_flags(hex: bool, dec: bool) -> Result<ValueFmt, String> {
        match (hex, dec) {
            (true, true) => Err("value format given twice (-h and -d)".to_string()),
            (true, false) => Ok(ValueFmt::Hex),
            (false, true) => Ok(ValueFmt::Dec),
            (false, false) => Ok(ValueFmt::Hex),
        }
    }

    pub fn from_name(s: &str) -> Result<ValueFmt, String> {
        match s {
            "hex" => Ok(ValueFmt::Hex),
            "dec" => Ok(ValueFmt::Dec),
            _ => Err(format!(
                "unknown value format: {s} (use \"hex\" or \"dec\")"
            )),
        }
    }

    /// Parses a poke value: whitespace is removed first ("16 22 4B A1"
    /// becomes "16224BA1"), then the string is format-checked and parsed
    /// as raw little-endian bytes (hex, the default) or as a number (dec).
    pub fn parse_value(self, t: ValType, s: &str) -> Result<[u8; 8], String> {
        let compact: String = s.split_whitespace().collect();
        match self {
            ValueFmt::Hex => parse_hex_le(t, &compact),
            ValueFmt::Dec => parse(t, &compact),
        }
    }
}

/// Parses a hex input string into the raw little-endian bytes of type
/// `t`: the digits are the byte sequence exactly as the RAW (LE) columns
/// display it — "16 22 4B A1" writes the bytes 16 22 4B A1. Shorter
/// input is zero-padded on the right (little-endian order). Errors on
/// non-hex characters, odd digit counts (whole bytes only), an `0x`
/// prefix (input is already hexadecimal), and input longer than the
/// type.
pub fn parse_hex_le(t: ValType, s: &str) -> Result<[u8; 8], String> {
    if s.is_empty() {
        return Err("empty hex value".to_string());
    }
    if !s.len().is_multiple_of(2) {
        return Err(format!(
            "invalid hex value: \"{s}\" (hex input is raw LE bytes and needs \
             whole byte pairs)"
        ));
    }
    if !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "invalid hex value: \"{s}\" (hex digits only; drop any 0x \
             prefix — hex input is already hexadecimal)"
        ));
    }
    let n = s.len() / 2;
    if n > t.size() {
        return Err(format!(
            "hex value is {n} bytes, more than the {}-byte type {}",
            t.size(),
            t.name()
        ));
    }
    let mut out = [0u8; 8];
    for (i, pair) in s.as_bytes().chunks(2).enumerate() {
        out[i] = u8::from_str_radix(std::str::from_utf8(pair).unwrap_or(""), 16)
            .map_err(|_| format!("invalid hex value: \"{s}\""))?;
    }
    Ok(out)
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

/// Raw bytes as plain hex pairs, in memory order.
pub fn encode_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 15) as usize] as char);
    }
    out
}

/// Inverse of [`encode_hex`]; None for anything but complete hex pairs.
pub fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    hex.as_bytes()
        .chunks(2)
        .map(|pair| match pair {
            [hi, lo] => Some(digit(*hi)? << 4 | digit(*lo)?),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_le_parses_raw_bytes() {
        let bytes = ValueFmt::Hex
            .parse_value(ValType::U32, "16 22 4B A1")
            .unwrap();
        assert_eq!(&bytes[..4], &[0x16, 0x22, 0x4b, 0xa1]);
        assert_eq!(
            ValueFmt::Hex.parse_value(ValType::U32, "16224ba1").unwrap(),
            bytes
        );
        let padded = ValueFmt::Hex.parse_value(ValType::U32, "1B").unwrap();
        assert_eq!(&padded[..4], &[0x1b, 0, 0, 0]);
        let f32_bytes = ValueFmt::Hex
            .parse_value(ValType::F32, "00 00 c5 42")
            .unwrap();
        assert_eq!(f32::from_le_bytes(f32_bytes[..4].try_into().unwrap()), 98.5);
        let b = ValueFmt::Hex.parse_value(ValType::Bool, "01").unwrap();
        assert_eq!(b[0], 1);
    }

    #[test]
    fn hex_le_rejects_bad_input() {
        assert!(ValueFmt::Hex.parse_value(ValType::U8, "").is_err());
        assert!(ValueFmt::Hex.parse_value(ValType::U8, "B").is_err());
        assert!(ValueFmt::Hex.parse_value(ValType::U8, "0x1b").is_err());
        assert!(ValueFmt::Hex.parse_value(ValType::U8, "zz").is_err());
        assert!(ValueFmt::Hex.parse_value(ValType::U8, "11 22 33").is_err());
        assert!(ValueFmt::Hex.parse_value(ValType::U8, "1122").is_err());
        assert!(ValueFmt::Hex
            .parse_value(ValType::U8, "11223344556677889900")
            .is_err());
    }

    #[test]
    fn dec_compacts_and_parses() {
        assert_eq!(
            ValueFmt::Dec.parse_value(ValType::U32, "1 000").unwrap()[..4].to_vec(),
            1000u32.to_le_bytes().to_vec()
        );
        assert_eq!(
            ValueFmt::Dec.parse_value(ValType::F64, "1.5").unwrap()[..8].to_vec(),
            1.5f64.to_le_bytes().to_vec()
        );
        assert!(ValueFmt::Dec.parse_value(ValType::U8, "300").is_err());
    }

    #[test]
    fn fmt_flags_and_names() {
        assert_eq!(ValueFmt::from_flags(false, false).unwrap(), ValueFmt::Hex);
        assert_eq!(ValueFmt::from_flags(false, true).unwrap(), ValueFmt::Dec);
        assert!(ValueFmt::from_flags(true, true).is_err());
        assert_eq!(ValueFmt::from_name("dec").unwrap(), ValueFmt::Dec);
        assert!(ValueFmt::from_name("bin").is_err());
    }

    #[test]
    fn hex_pairs() {
        assert_eq!(encode_hex(&[0xde, 0xad, 0x00]), "dead00");
        assert_eq!(decode_hex("dead00"), Some(vec![0xde, 0xad, 0x00]));
        assert!(decode_hex("0xdead").is_none());
        assert!(decode_hex("dea").is_none());
    }
}
