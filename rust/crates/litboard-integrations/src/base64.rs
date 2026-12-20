//! 纯 Rust 标准 Base64 编解码（UTF-8 字符串与字节切片）。

use crate::IntegrationError;

const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// 将字节切片编码为标准 Base64 字符串。
pub fn encode_bytes(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(b2 & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// 将 UTF-8 字符串编码为标准 Base64。
pub fn encode_str(input: &str) -> String {
    encode_bytes(input.as_bytes())
}

/// 将标准 Base64 字符串解码为原始字节。
pub fn decode_bytes(input: &str) -> Result<Vec<u8>, IntegrationError> {
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !clean.len().is_multiple_of(4) {
        return Err(IntegrationError::Decode("Base64 长度非 4 的倍数".into()));
    }
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.chunks(4) {
        decode_quad(chunk, &mut out)?;
    }
    Ok(out)
}

/// 解码单组 4 字符 Base64 块。
fn decode_quad(chunk: &[u8], out: &mut Vec<u8>) -> Result<(), IntegrationError> {
    let v0 = decode_val(chunk[0])?;
    let v1 = decode_val(chunk[1])?;
    out.push((v0 << 2) | (v1 >> 4));
    if chunk[2] != b'=' {
        let v2 = decode_val(chunk[2])?;
        out.push((v1 << 4) | (v2 >> 2));
        if chunk[3] != b'=' {
            let v3 = decode_val(chunk[3])?;
            out.push((v2 << 6) | v3);
        }
    }
    Ok(())
}

/// 将单个 Base64 字符映射为 6-bit 数值。
fn decode_val(byte: u8) -> Result<u8, IntegrationError> {
    match byte {
        b'A'..=b'Z' => Ok(byte - b'A'),
        b'a'..=b'z' => Ok(byte - b'a' + 26),
        b'0'..=b'9' => Ok(byte - b'0' + 52),
        b'+' => Ok(62),
        b'/' => Ok(63),
        _ => Err(IntegrationError::Decode(format!("非法 Base64 字符：{byte}"))),
    }
}

/// 将标准 Base64 字符串解码为 UTF-8 字符串。
pub fn decode_str(input: &str) -> Result<String, IntegrationError> {
    let bytes = decode_bytes(input)?;
    String::from_utf8(bytes)
        .map_err(|e| IntegrationError::Decode(format!("Base64 内容非有效 UTF-8：{e}")))
}
