//! UTC 日期窗口及真实出版日期验证，缺失日不能伪造成 1 日。

use super::invalid;
use crate::ResearchError;
use std::time::{SystemTime, UNIX_EPOCH};

pub(in super::super) struct DateWindow {
    pub start: String,
    pub end: String,
}

impl DateWindow {
    /// 按当前 UTC 日期生成最近若干天的检索窗口。
    pub(super) fn recent(days: u64) -> Result<Option<Self>, ResearchError> {
        if days == 0 { return Ok(None); }
        let today = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| invalid("系统日期无效"))?.as_secs() / 86_400;
        Self::at_day(today as i64, days).map(Some)
    }

    /// 按指定历元日计算有界日期窗口。
    fn at_day(today: i64, days: u64) -> Result<Self, ResearchError> {
        let days = i64::try_from(days).map_err(|_| invalid("days 超过公历日期范围"))?;
        let start = today.checked_sub(days).filter(|day| *day >= -719_162).ok_or_else(|| invalid("days 超过公历日期范围"))?;
        Ok(Self { start:iso_day(start), end:iso_day(today) })
    }

    /// 判断有效出版日期是否位于检索窗口内。
    pub(in super::super) fn contains(&self, date: &str) -> bool {
        date.len() == 10 && canonical_date(date).as_deref() == Some(date)
            && date >= self.start.as_str() && date <= self.end.as_str()
    }
}

/// 使用公历历元换算，支持闰年和跨年窗口。
fn iso_day(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// 保留年、月或完整日期的原始精度。
pub(super) fn canonical_date(value: &str) -> Option<String> {
    let parts = value.split('-').collect::<Vec<_>>();
    if parts.len() > 3 || parts[0].len() != 4 || parts.iter().any(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit())) { return None; }
    let nums = parts.iter().map(|part| part.parse::<u64>()).collect::<Result<Vec<_>,_>>().ok()?;
    date_parts(&nums)
}

/// 校验公历年月日并保留原始日期精度。
pub(super) fn date_parts(parts: &[u64]) -> Option<String> {
    let year = *parts.first()?;
    if !(1..=9999).contains(&year) || parts.len() > 3 { return None; }
    let mut date = format!("{year:04}");
    if let Some(&month) = parts.get(1) {
        let max = month_days(year, month)?;
        date.push_str(&format!("-{month:02}"));
        if let Some(&day) = parts.get(2) {
            if !(1..=max).contains(&day) { return None; }
            date.push_str(&format!("-{day:02}"));
        }
    }
    Some(date)
}

/// 按公历闰年规则计算指定月份天数。
fn month_days(year: u64, month: u64) -> Option<u64> {
    Some(match month {
        1|3|5|7|8|10|12 => 31,
        4|6|9|11 => 30,
        2 => 28 + u64::from(year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 验证历元、闰年窗口及不完整日期排除规则。
    #[test]
    fn utc_date_window_handles_epoch_leap_year_and_partial_dates() {
        assert_eq!(iso_day(0), "1970-01-01");
        assert_eq!(iso_day(-719_162), "0001-01-01");
        let window = DateWindow::at_day(19_783, 2).unwrap();
        assert_eq!(window.end, "2024-03-01");
        assert_eq!(window.start, "2024-02-28");
        assert!(window.contains("2024-02-29"));
        for date in ["2024-02-27","2024-03-02","2024-02","2024","2024-02-30","2024-2-9"] { assert!(!window.contains(date)); }
        assert!(DateWindow::at_day(0,u64::MAX).is_err());
    }
}
