use crate::models::{youtube::Window, ImportResult};
use chrono::{DateTime, Days, Local, NaiveDate};

pub(super) fn parse(day: &str) -> ImportResult<NaiveDate> {
    NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .ok()
        .filter(|parsed| parsed.format("%Y-%m-%d").to_string() == day && day.len() == 10)
        .ok_or_else(|| "发布日期必须是有效的 YYYY-MM-DD".into())
}

pub(super) fn local_day(ms: i64) -> ImportResult<NaiveDate> {
    Ok(DateTime::from_timestamp_millis(ms)
        .ok_or("无效的 YouTube 任务时刻")?
        .with_timezone(&Local)
        .date_naive())
}

pub(super) fn before(day: NaiveDate, days: u64) -> ImportResult<NaiveDate> {
    day.checked_sub_days(Days::new(days))
        .ok_or_else(|| "YouTube 采集日期范围超限".into())
}

#[cfg(test)]
pub(super) fn local_boundary(day: NaiveDate) -> ImportResult<i64> {
    (0..24)
        .find_map(|hour| {
            day.and_hms_opt(hour, 0, 0)?
                .and_local_timezone(Local)
                .earliest()
        })
        .map(|time| time.timestamp_millis())
        .ok_or_else(|| "本机不存在该 YouTube 采集日期".into())
}

pub(in crate::services) fn recent_window(days: u32, to_ms: i64) -> ImportResult<Window> {
    let days_before = days.checked_sub(1).ok_or("采集天数必须为正整数")?;
    let current = local_day(to_ms)?;
    let first = before(current, u64::from(days_before))?;
    if parse(&first.to_string()).is_err() {
        return Err("YouTube 采集日期范围超限".into());
    }
    Ok(Window {
        from_date: first,
        to_date: current,
    })
}

pub(super) fn metric_due(
    published: NaiveDate,
    today: NaiveDate,
    previous: Option<NaiveDate>,
) -> bool {
    match today.signed_duration_since(published).num_days() {
        0..=1 => true,
        2..=4 => previous.is_none_or(|day| day < today),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_window_counts_inclusive_local_days_across_months_and_leap_day() -> ImportResult<()> {
        let today = parse("2026-12-20")?;
        let now = local_boundary(today)? + 36_000_000;
        let first = recent_window(90, now)?;
        assert_eq!(first.from_date, parse("2026-09-22")?);
        assert_eq!(first.to_date, today);
        assert!(!first.contains(parse("2026-09-21")?));
        assert!(first.contains(first.from_date));
        assert!(first.contains(today));
        let one_day = recent_window(1, now)?;
        assert_eq!((one_day.from_date, one_day.to_date), (today, today));
        assert_eq!(before(parse("2024-03-01")?, 1)?, parse("2024-02-29")?);
        assert!(recent_window(0, now).is_err());
        assert!(parse("2026-2-3").is_err());
        assert!(parse("2026-02-30").is_err());
        Ok(())
    }

    #[test]
    fn metrics_use_calendar_day_and_previous_successful_observation_date() -> ImportResult<()> {
        let published = parse("2024-02-27")?;
        for date in ["2024-02-27", "2024-02-28"] {
            let today = parse(date)?;
            assert!(metric_due(published, today, Some(today)));
        }
        for date in ["2024-02-29", "2024-03-01", "2024-03-02"] {
            let today = parse(date)?;
            assert!(metric_due(published, today, None));
            assert!(metric_due(published, today, Some(before(today, 1)?)));
            assert!(!metric_due(published, today, Some(today)));
        }
        assert!(!metric_due(published, parse("2024-03-03")?, None));
        assert!(!metric_due(published, parse("2024-02-26")?, None));
        Ok(())
    }
}
