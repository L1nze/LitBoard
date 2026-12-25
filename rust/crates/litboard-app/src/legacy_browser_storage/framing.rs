//! 校验 LevelDB 帧与清单，避免恢复器把损坏误当日志结尾。

use super::snapshot::Files;
use std::collections::BTreeMap;

const BLOCK: usize = 32 * 1024;
const BAD: &str = "LevelDB 清单或写日志不完整";

#[derive(Default)]
struct Manifest {
    log: Option<u64>,
    previous: u64,
    next: Option<u64>,
    sequence: Option<u64>,
    tables: BTreeMap<(u64, u64), u64>,
}

/// 限定加载清单引用的表和现行写日志。
pub(super) fn live_files(files: &Files) -> Result<Vec<&str>, String> {
    let current = files.get("CURRENT").ok_or("缺少 LevelDB CURRENT")?;
    let manifest = std::str::from_utf8(current).ok().and_then(|s| s.strip_suffix('\n'))
        .filter(|name| name.strip_prefix("MANIFEST-").and_then(file_number).is_some())
        .ok_or(BAD)?;
    let mut state = Manifest::default();
    records(files.get(manifest).ok_or(BAD)?, |record| state.apply(record))?;
    let log = state.log.ok_or(BAD)?;
    let next = state.next.filter(|n| *n > log && *n > state.previous).ok_or(BAD)?;
    state.sequence.filter(|n| *n < (1 << 56)).ok_or(BAD)?;
    let mut names = vec!["CURRENT", manifest];
    state.add_tables(next, files, &mut names)?;
    state.add_logs(log, files, &mut names)?;
    Ok(names)
}

impl Manifest {
    /// 检查清单中当前表的编号、长度与完整性。
    fn add_tables<'a>(&self, next: u64, files: &'a Files, names: &mut Vec<&'a str>) -> Result<(), String> {
        for (&(_, number), &size) in &self.tables {
            let name = format!("{number:06}.ldb");
            let (name, bytes) = files.get_key_value(&name).ok_or("缺少 LevelDB 当前表")?;
            if number >= next || size != bytes.len() as u64 || names.contains(&name.as_str()) {
                return Err(BAD.into());
            }
            super::table::validate(bytes)?;
            names.push(name);
        }
        Ok(())
    }

    /// 顺序核验现行日志，不载入陈旧日志。
    fn add_logs<'a>(&self, log: u64, files: &'a Files, names: &mut Vec<&'a str>) -> Result<(), String> {
        let mut sequence = 0;
        let mut logs: Vec<_> = files.iter().filter_map(|(name, bytes)| {
            let number = file_number(name.strip_suffix(".log")?)?;
            (number >= log || number == self.previous).then_some((number, name, bytes))
        }).collect();
        logs.sort_unstable_by_key(|(number, _, _)| *number);
        if logs.is_empty() || [log, self.previous].iter().any(|n| *n != 0 && !logs.iter().any(|l| l.0 == *n)) {
            return Err("缺少 LevelDB 当前写日志".into());
        }
        for (_, name, bytes) in logs {
            records(bytes, |record| batch(record, &mut sequence))?;
            names.push(name);
        }
        Ok(())
    }

    /// 解析清单编辑，记录最后引用的文件。
    fn apply(&mut self, mut data: &[u8]) -> Result<(), String> {
        while !data.is_empty() {
            match number(&mut data)? {
                1 if field(&mut data)? == b"leveldb.BytewiseComparator" => (),
                2 => self.log = Some(number(&mut data)?),
                3 => self.next = Some(number(&mut data)?),
                4 => self.sequence = Some(number(&mut data)?),
                5 => { level(&mut data)?; internal(&mut data)?; }
                6 => { self.tables.remove(&(level(&mut data)?, number(&mut data)?)); }
                7 => {
                    let key = (level(&mut data)?, number(&mut data)?);
                    let size = number(&mut data)?;
                    internal(&mut data)?;
                    internal(&mut data)?;
                    self.tables.insert(key, size);
                }
                9 => self.previous = number(&mut data)?,
                _ => return Err("LevelDB 清单含未知格式".into()),
            }
        }
        Ok(())
    }
}

/// 校验日志记录分片、截断与校验和。
fn records(bytes: &[u8], mut read: impl FnMut(&[u8]) -> Result<(), String>) -> Result<(), String> {
    let mut partial: Option<Vec<u8>> = None;
    for mut block in bytes.chunks(BLOCK) {
        while block.len() >= 7 {
            let length = usize::from(u16::from_le_bytes([block[4], block[5]]));
            let kind = block[6];
            let fragment = block.get(7..7 + length).ok_or(BAD)?;
            if !checksum(&block[6..7 + length], &block[..4]) { return Err(BAD.into()); }
            match (kind, &mut partial) {
                (1, None) if length > 0 => read(fragment)?,
                (2, None) => partial = Some(fragment.to_vec()),
                (3, Some(record)) => record.extend_from_slice(fragment),
                (4, Some(record)) => {
                    record.extend_from_slice(fragment);
                    read(record)?;
                    partial = None;
                }
                _ => return Err(BAD.into()),
            }
            block = &block[7 + length..];
        }
        if block.iter().any(|byte| *byte != 0) { return Err(BAD.into()); }
    }
    if partial.is_some() { return Err(BAD.into()); }
    Ok(())
}

/// 核对批次的序号、操作类型与字段边界。
fn batch(mut data: &[u8], last: &mut u64) -> Result<(), String> {
    let start = u64::from_le_bytes(take(&mut data, 8)?.try_into().map_err(|_| BAD)?);
    let count = u32::from_le_bytes(take(&mut data, 4)?.try_into().map_err(|_| BAD)?);
    let end = start.checked_add(u64::from(count)).filter(|end| start < (1 << 56) && *end <= 1 << 56).ok_or(BAD)?;
    if start <= *last { return Err(BAD.into()); }
    for _ in 0..count {
        let operation = take(&mut data, 1)?[0];
        field(&mut data)?;
        match operation {
            0 => (),
            1 => { field(&mut data)?; }
            _ => return Err(BAD.into()),
        }
    }
    if !data.is_empty() { return Err(BAD.into()); }
    *last = end - 1;
    Ok(())
}

/// 核验清单中的层级。
fn level(data: &mut &[u8]) -> Result<u64, String> {
    let level = number(data)?;
    if level >= 7 { return Err(BAD.into()); }
    Ok(level)
}

/// 校验内部键末尾的序号和类型字段。
fn internal(data: &mut &[u8]) -> Result<(), String> {
    let key = field(data)?;
    if key.len() < 8 || key[key.len() - 8] > 1 { return Err(BAD.into()); }
    Ok(())
}

/// 只接受 LevelDB 规范编号。
pub(super) fn file_number(text: &str) -> Option<u64> {
    let n = text.parse::<u64>().ok()?;
    (n > 0 && n < (1 << 56) && format!("{n:06}") == text).then_some(n)
}

/// 解码有界的无符号变长整数。
pub(super) fn number(data: &mut &[u8]) -> Result<u64, String> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let byte = take(data, 1)?[0];
        if shift == 63 && byte > 1 { break; }
        value |= u64::from(byte & 127) << shift;
        if byte < 128 { return Ok(value); }
    }
    Err(BAD.into())
}

/// 读取带变长长度前缀的字段。
fn field<'a>(data: &mut &'a [u8]) -> Result<&'a [u8], String> {
    let length = usize::try_from(number(data)?).map_err(|_| BAD)?;
    take(data, length)
}

/// 从缓冲区读取定长数据。
pub(super) fn take<'a>(data: &mut &'a [u8], len: usize) -> Result<&'a [u8], String> {
    let (head, tail) = data.split_at_checked(len).ok_or(BAD)?;
    *data = tail;
    Ok(head)
}

/// 计算 LevelDB 存储的掩码 CRC32C。
pub(super) fn checksum(data: &[u8], encoded: &[u8]) -> bool {
    masked_crc(data) == encoded
}

/// 生成 LevelDB 记录使用的掩码 CRC32C 字节。
pub(super) fn masked_crc(data: &[u8]) -> [u8; 4] {
    const CRC: [u32; 16] = crc_nibbles();
    let mut crc = u32::MAX;
    for &byte in data {
        crc ^= u32::from(byte);
        crc = (crc >> 4) ^ CRC[(crc & 15) as usize];
        crc = (crc >> 4) ^ CRC[(crc & 15) as usize];
    }
    (!crc).rotate_right(15).wrapping_add(0xa282_ead8).to_le_bytes()
}

/// 生成 CRC32C 半字节校验表。
const fn crc_nibbles() -> [u32; 16] {
    let mut table = [0; 16];
    let mut index = 0;
    while index < 16 {
        let mut crc = index as u32;
        let mut bits = 0;
        while bits < 4 {
            crc = (crc >> 1) ^ (0x82f6_3b78 * (crc & 1));
            bits += 1;
        }
        table[index] = crc;
        index += 1;
    }
    table
}
