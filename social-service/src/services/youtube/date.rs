use crate::{
    models::{youtube::Window, ImportResult},
    services::video::date::{self, DateError},
};
use chrono::NaiveDate;

pub(super) use date::metric_due;

fn error(error: DateError) -> Box<dyn std::error::Error + Send + Sync> {
    match error {
        DateError::InvalidInstant => "无效的 YouTube 任务时刻".into(),
        DateError::OutOfRange => "YouTube 采集日期范围超限".into(),
        #[cfg(test)]
        DateError::MissingLocalDay => "本机不存在该 YouTube 采集日期".into(),
        other => other.to_string().into(),
    }
}

pub(super) fn parse(day: &str) -> ImportResult<NaiveDate> {
    date::parse(day).map_err(error)
}
pub(super) fn local_day(ms: i64) -> ImportResult<NaiveDate> {
    date::local_day(ms).map_err(error)
}
pub(super) fn before(day: NaiveDate, days: u64) -> ImportResult<NaiveDate> {
    date::before(day, days).map_err(error)
}
#[cfg(test)]
pub(super) fn local_boundary(day: NaiveDate) -> ImportResult<i64> {
    date::local_boundary(day).map_err(error)
}
pub(in crate::services) fn recent_window(days: u32, to_ms: i64) -> ImportResult<Window> {
    date::recent_window(days, to_ms).map_err(error)
}
