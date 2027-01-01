//! Shared local read-query rules for X articles, posts and comments.
use crate::models::{
    api::{QueryError, QueryResult, XAuthor, XMetrics},
    short_post::{PostAuthor, PostMetrics},
};
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone};
use std::cmp::Ordering;

pub(crate) fn boundary(raw: &str, end: bool) -> QueryResult<i64> {
    let s = raw.trim();
    if let Ok(ms) = s.parse() {
        return Ok(ms);
    }
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Ok(t.timestamp_millis());
    }
    let invalid = QueryError::Invalid("时间应为日期、ISO 8601 时间或毫秒时间戳");
    let local = if let Ok(day) = s.parse::<NaiveDate>() {
        if end {
            day.and_hms_milli_opt(23, 59, 59, 999)
        } else {
            day.and_hms_opt(0, 0, 0)
        }
    } else {
        s.parse::<NaiveDateTime>().ok()
    };
    local
        .and_then(|t| Local.from_local_datetime(&t).single())
        .map(|t| t.timestamp_millis())
        .ok_or(invalid)
}

pub(crate) fn handle(raw: &str) -> String {
    format!("@{}", raw.trim_start_matches('@'))
}
pub(crate) fn author(a: &PostAuthor) -> XAuthor {
    XAuthor {
        handle: handle(&a.handle),
        name: a.name.clone(),
    }
}
pub(crate) fn metrics(m: &PostMetrics) -> XMetrics {
    let decimal = |n: Option<u64>| n.map(|n| n.to_string());
    XMetrics {
        views: decimal(m.views),
        likes: decimal(m.likes),
        bookmarks: decimal(m.bookmarks),
        replies: decimal(m.replies),
        reposts: decimal(m.reposts),
        quotes: decimal(m.quotes),
    }
}
pub(crate) fn timestamp(ms: i64) -> Option<String> {
    DateTime::from_timestamp_millis(ms).map(|t| t.to_rfc3339_opts(SecondsFormat::AutoSi, true))
}
pub(crate) fn source_url(url: &str) -> String {
    if url.starts_with("https://") || url.starts_with("http://") {
        url.into()
    } else {
        String::new()
    }
}
pub(crate) fn id(id: &str) -> QueryResult<()> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(QueryError::Invalid("原帖 ID 应为纯数字字符串"));
    }
    Ok(())
}
pub(crate) fn terms(raw: Option<&str>) -> Vec<String> {
    raw.unwrap_or_default()
        .split(',')
        .map(|s| s.trim().trim_start_matches('@').to_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}
pub(crate) fn matches_author(a: &PostAuthor, terms: &[String]) -> bool {
    terms.iter().any(|s| {
        a.handle.trim_start_matches('@').to_lowercase() == *s || a.name.to_lowercase().contains(s)
    })
}
pub(crate) fn pagination(limit: u32, order: Option<&str>) -> QueryResult<()> {
    if !(1..=100).contains(&limit) {
        return Err(QueryError::Invalid("limit 应为 1 至 100"));
    }
    if !matches!(order, None | Some("asc" | "desc")) {
        return Err(QueryError::Invalid("排序方向应为 asc 或 desc"));
    }
    Ok(())
}
pub(crate) fn compare<T: Ord>(a: Option<T>, b: Option<T>, asc: bool) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => {
            if asc {
                a.cmp(&b)
            } else {
                b.cmp(&a)
            }
        }
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
    }
}
