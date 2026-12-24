//! 在内存恢复前校验 LevelDB 表的索引、数据块与校验和。

use super::framing::{checksum, number, take};
use rusty_leveldb::{Compressor, compressor::SnappyCompressor};

const BAD: &str = "LevelDB 表损坏或格式不受支持";
const MAX_BLOCK: u64 = 16 * 1024 * 1024;
const MAGIC: [u8; 8] = 0xdb47_7524_8b80_fb57_u64.to_le_bytes();

/// 核对表尾和索引引用的全部块。
pub(super) fn validate(file: &[u8]) -> Result<(), String> {
    let footer_at = file.len().checked_sub(48).ok_or(BAD)?;
    let (body, footer) = file.split_at(footer_at);
    if footer[40..] != MAGIC { return Err(BAD.into()); }
    let mut handles = &footer[..40];
    let meta = block(body, &mut handles)?;
    let index = block(body, &mut handles)?;
    if handles.iter().any(|byte| *byte != 0) { return Err(BAD.into()); }
    let mut end = 0;
    entries(&index, |mut handle| {
        let offset = number(&mut handle)?;
        if offset < end { return Err(BAD.into()); }
        let size = number(&mut handle)?;
        end = offset.checked_add(size).and_then(|n| n.checked_add(5)).ok_or(BAD)?;
        entries(&indexed_block(body, offset, size)?, |_| Ok(()))
    })?;
    entries(&meta, |mut handle| block(body, &mut handle).map(|_| ()))
}

/// 检验重启边界与条目长度，循索引访问值。
fn entries(raw: &[u8], mut value: impl FnMut(&[u8]) -> Result<(), String>) -> Result<(), String> {
    let (data, restarts) = split_restarts(raw)?;
    let mut data = data;
    let mut previous = 0;
    let mut offsets = restarts.iter().map(|part| u32::from_le_bytes(*part) as usize).peekable();
    let full_len = data.len();
    while !data.is_empty() {
        let position = full_len - data.len();
        let shared = length(&mut data)?;
        if offsets.peek().is_some_and(|offset| *offset <= position)
            && (shared != 0 || offsets.next() != Some(position)) {
            return Err(BAD.into());
        }
        if shared > previous { return Err(BAD.into()); }
        let unshared = length(&mut data)?;
        let size = length(&mut data)?;
        take(&mut data, unshared)?;
        value(take(&mut data, size)?)?;
        previous = shared.checked_add(unshared).ok_or(BAD)?;
    }
    if offsets.next().is_some_and(|zero| full_len != 0 || zero != 0) || offsets.next().is_some() {
        return Err(BAD.into());
    }
    Ok(())
}

/// 分离表块的条目区与重启位置。
fn split_restarts(raw: &[u8]) -> Result<(&[u8], &[[u8; 4]]), String> {
    let count_at = raw.len().checked_sub(4).ok_or(BAD)?;
    let count = fixed(&raw[count_at..]);
    let start = count.checked_mul(4).and_then(|n| count_at.checked_sub(n)).ok_or(BAD)?;
    let (offsets, tail) = raw[start..count_at].as_chunks::<4>();
    if !tail.is_empty() || offsets.first() != Some(&[0; 4]) { return Err(BAD.into()); }
    Ok((&raw[..start], offsets))
}

/// 读出块索引所指向的内容。
fn block(file: &[u8], handle: &mut &[u8]) -> Result<Vec<u8>, String> {
    let offset = number(handle)?;
    let size = number(handle)?;
    indexed_block(file, offset, size)
}

/// 校验块范围、校验和和解压大小。
fn indexed_block(file: &[u8], offset: u64, size: u64) -> Result<Vec<u8>, String> {
    let offset = usize::try_from(offset).map_err(|_| BAD)?;
    let size = usize::try_from(size).map_err(|_| BAD)?;
    let end = offset.checked_add(size).and_then(|n| n.checked_add(5)).ok_or(BAD)?;
    let block = file.get(offset..end).ok_or(BAD)?;
    if !checksum(&block[..size + 1], &block[size + 1..]) { return Err(BAD.into()); }
    let data = &block[..size];
    match block[size] {
        0 if (size as u64) <= MAX_BLOCK => Ok(data.to_vec()),
        1 if number(&mut &data[..])? <= MAX_BLOCK => SnappyCompressor.decode(data.to_vec()).map_err(|_| BAD.into()),
        _ => Err(BAD.into()),
    }
}

/// 将变长字段长度转换为内存下标。
fn length(data: &mut &[u8]) -> Result<usize, String> {
    usize::try_from(number(data)?).map_err(|_| BAD.into())
}

/// 解码已验证为四字节的重启位置。
fn fixed(bytes: &[u8]) -> usize {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize
}
