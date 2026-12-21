//! 接收毫秒整数或带时区的 ISO 时间，统一存储为毫秒。

use serde::{Deserialize, Deserializer};

#[derive(Deserialize)]
#[serde(untagged)]
enum Timestamp { Millis(i64), Iso(String) }

/// 将两种清单时间解析为毫秒。
pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    match Timestamp::deserialize(d)? {
        Timestamp::Millis(ms) => Ok(ms),
        Timestamp::Iso(s) => parse(&s).ok_or_else(|| serde::de::Error::custom("无效的快照创建时间")),
    }
}

/// 解析定长十进制字段。
fn digits(s: &str, len: usize) -> Option<i64> {
    if s.len() != len || !s.bytes().all(|b| b.is_ascii_digit()) { return None; }
    s.parse().ok()
}

/// 计算公历年开始前的总天数。
fn year_start(year: i64) -> i64 {
    let y = year - 1;
    y * 365 + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400)
}

/// 校验公历日期并换算为纪元日。
fn days(date: &str) -> Option<i64> {
    let (y, rest) = date.split_once('-')?;
    let (m, d) = rest.split_once('-')?;
    let (y, m, d) = (digits(y, 4)?, digits(m, 2)? as usize, digits(d, 2)?);
    let feb = year_start(y + 1) - year_start(y) - 337;
    let lengths = [31, feb, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=12).contains(&m) || !(1..=lengths[m - 1]).contains(&d) { return None; }
    Some(year_start(y) - year_start(1970) + lengths[..m - 1].iter().sum::<i64>() + d - 1)
}

/// 校验时分并返回分钟数。
fn minutes(s: &str) -> Option<i64> {
    let (h, m) = s.split_once(':')?;
    let (h, m) = (digits(h, 2)?, digits(m, 2)?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// 解析时区和小数秒并统一为协调世界时。
fn parse(s: &str) -> Option<i64> {
    let (date, clock) = s.split_once(['T', 't'])?;
    let (time, offset) = if let Some(t) = clock.strip_suffix(['Z', 'z']) {
        (t, 0)
    } else {
        let (t, zone) = clock.split_at(clock.find(['+', '-'])?);
        (t, minutes(&zone[1..])? * if zone.starts_with('-') { -1 } else { 1 })
    };
    let (hm, sec) = time.rsplit_once(':')?;
    let (sec, frac) = if let Some((sec, f)) = sec.split_once('.') {
        if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) { return None; }
        (sec, digits(&format!("{f}000")[..3], 3)?)
    } else { (sec, 0) };
    let sec = digits(sec, 2)?;
    if sec >= 60 { return None; }
    Some(((days(date)? * 1440 + minutes(hm)? - offset) * 60 + sec) * 1000 + frac)
}
