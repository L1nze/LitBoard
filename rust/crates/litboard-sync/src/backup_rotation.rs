//! 按真实时间轮换已核验的云端库备份，清单或版本不确定时保留。

use crate::envelope::parse_with_presence;
use crate::mirror::is_strong_etag;
use crate::propfind_xml::{PROPFIND_BODY, parse_propfind_entries};
use crate::webdav::{WebDavMethod, WebDavOptions, WebDavRequest, WebDavTransport, join_url};
use std::cmp::Reverse;

const KEEP: usize = 5;
const PRUNE_AT: usize = 8;
const LISTING_LIMIT: usize = 750;

/// 解析 Rust 毫秒名或 Electron 毫秒名。
pub(super) fn backup_time(name: &str) -> Option<i64> {
    let stamp = name.strip_prefix("library-")?.strip_suffix(".json")?;
    if stamp.len() == 16 && stamp.bytes().all(|byte| byte.is_ascii_digit()) {
        return stamp.parse().ok();
    }
    electron_time(stamp)
}

/// 将合法的旧版 UTC 日期转为 Unix 毫秒。
fn electron_time(stamp: &str) -> Option<i64> {
    let [year, month, day, hour, min, sec, millis] = parse_electron_stamp(stamp)?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let months = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let month = usize::try_from(month - 1).ok()?;
    if day < 1 || day > *months.get(month)? || hour > 23 || min > 59 || sec > 59 {
        return None;
    }
    let days = days_before(year) - days_before(1970) + months[..month].iter().sum::<i64>() + day - 1;
    Some((((days * 24 + hour) * 60 + min) * 60 + sec) * 1000 + millis)
}

/// 仅接受旧版实际生成的日期字段及分隔符。
fn parse_electron_stamp(stamp: &str) -> Option<[i64; 7]> {
    let bytes = stamp.as_bytes();
    if bytes.len() != 24 || !bytes.is_ascii() || bytes[23] != b'Z' || bytes[10] != b'T'
        || [4, 7, 13, 16, 19].into_iter().any(|i| bytes[i] != b'-') {
        return None;
    }
    let fields = [&stamp[..4], &stamp[5..7], &stamp[8..10], &stamp[11..13], &stamp[14..16],
        &stamp[17..19], &stamp[20..23]];
    let mut result = [0; 7];
    for (value, field) in result.iter_mut().zip(fields) {
        if !field.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        *value = field.parse().ok()?;
    }
    Some(result)
}

/// 计算指定年份前的公历天数。
fn days_before(year: i64) -> i64 {
    let previous = year - 1;
    365 * previous + previous.div_euclid(4) - previous.div_euclid(100) + previous.div_euclid(400)
}

type Backup = (i64, String, String);

/// 超过八份后条件删除，失败时停止。
pub(super) fn prune_remote_backups<T: WebDavTransport>(
    transport: &mut T, opts: &WebDavOptions, backups_url: &str, created: &str,
) -> usize {
    let Some(verified) = verified_backups(transport, opts, backups_url) else { return 0 };
    if verified.len() <= PRUNE_AT || !verified[..KEEP].iter().any(|(_, name, _)| name == created) {
        return 0;
    }
    let mut deleted = 0;
    for (_, name, etag) in verified.into_iter().skip(KEEP) {
        let mut headers = opts.headers.clone();
        headers.insert("If-Match".into(), etag);
        let Ok(resp) = transport.execute(WebDavRequest {
            method: WebDavMethod::Delete,
            url: join_url(backups_url, &name),
            headers,
            body: Vec::new(),
        }) else { break };
        match resp.status {
            200 | 204 => deleted += 1,
            404 => continue,
            _ => break,
        }
    }
    deleted
}

/// 读取完整清单并验证候选备份内容与版本。
fn verified_backups<T: WebDavTransport>(
    transport: &mut T, opts: &WebDavOptions, backups_url: &str,
) -> Option<Vec<Backup>> {
    let mut entries = list_candidates(transport, opts, backups_url)?;
    if entries.len() <= PRUNE_AT {
        return Some(Vec::new());
    }
    entries.sort_unstable_by_key(|entry| Reverse(entry.0));
    if entries.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return None;
    }
    let mut verified = Vec::new();
    for entry in entries {
        if is_library_backup(transport, opts, &join_url(backups_url, &entry.1), &entry.2)? {
            verified.push(entry);
        }
    }
    Some(verified)
}

/// 只接受含目录自身的完整单页清单。
fn list_candidates<T: WebDavTransport>(
    transport: &mut T, opts: &WebDavOptions, backups_url: &str,
) -> Option<Vec<Backup>> {
    let mut headers = opts.headers.clone();
    headers.insert("Depth".into(), "1".into());
    headers.insert("Content-Type".into(), "application/xml; charset=utf-8".into());
    headers.insert("Cache-Control".into(), "no-cache".into());
    let response = transport.execute(WebDavRequest {
        method: WebDavMethod::Propfind,
        url: backups_url.to_owned(),
        headers,
        body: PROPFIND_BODY.as_bytes().to_vec(),
    }).ok()?;
    if response.status != 207 || response.header("content-range").is_some() || response.header("link").is_some() {
        return None;
    }
    let listing = parse_propfind_entries(response.text().ok()?, backups_url, true)?;
    if listing.response_count != listing.folders.len() + listing.files.len() + 1
        || listing.response_count >= LISTING_LIMIT {
        return None;
    }
    Some(listing.files.into_iter().filter_map(|(name, etag)| {
        backup_time(&name).map(|time| (time, name, etag))
    }).collect())
}

/// 同一强版本的同步信封才可列入轮换。
fn is_library_backup<T: WebDavTransport>(
    transport: &mut T, opts: &WebDavOptions, url: &str, etag: &str,
) -> Option<bool> {
    if !is_strong_etag(Some(etag)) {
        return None;
    }
    let mut headers = opts.headers.clone();
    headers.insert("Cache-Control".into(), "no-cache".into());
    headers.insert("If-Match".into(), etag.to_owned());
    let response = transport.execute(WebDavRequest {
        method: WebDavMethod::Get,
        url: url.to_owned(),
        headers,
        body: Vec::new(),
    }).ok()?;
    if response.status != 200 || response.header("etag") != Some(etag) {
        return None;
    }
    Some(response.text().ok().and_then(|body| parse_with_presence(body).ok())
        .is_some_and(|(envelope, omitted)| envelope.sync_version.is_some()
            && !omitted.iter().any(|key| key == "papers")))
}
