use crate::{
    models::api::{self, QueryError, QueryResult},
    repositories::archive::Library,
};
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone};
use std::{collections::HashSet, path::Path};

pub fn authors(data: &Path, q: api::AuthorQuery) -> QueryResult<Vec<api::AuthorSummary>> {
    Ok(Library::open(data)?.authors(&q)?)
}
fn boundary(raw: &str, end: bool) -> QueryResult<i64> {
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
pub fn query_articles(data: &Path, q: api::ArticleQuery) -> QueryResult<api::ArticlePage> {
    q.validate()?;
    let from = q.from.as_deref().map(|s| boundary(s, false)).transpose()?;
    let to = q.to.as_deref().map(|s| boundary(s, true)).transpose()?;
    if matches!((from,to),(Some(start),Some(end)) if start>end) {
        return Err(QueryError::Invalid("起始时间不能晚于结束时间"));
    }
    Ok(Library::open(data)?.query_articles(&q, from, to)?)
}
fn render(lib: &mut Library, id: &str) -> QueryResult<api::ArticleContent> {
    let (a, collected_ms, body, mut blocks) =
        lib.current_content(id)?.ok_or(QueryError::NotFound)?;
    if blocks.is_empty() {
        let text = if body.trim().is_empty() && a.state == "excerpt" {
            a.excerpt.clone().unwrap_or_default()
        } else {
            body
        };
        if !text.trim().is_empty() {
            blocks.push(api::PublicBlock {
                kind: "text".into(),
                text: Some(text),
            })
        }
    }
    let mut markdown = format!(
        "# {}\n\n- 作者：{} ({})\n- 发布时间：{}\n- 原文链接：{}\n- 状态：{}\n\n---",
        a.title,
        a.author,
        a.handle,
        a.published.as_deref().unwrap_or("未知"),
        a.source_url,
        a.state
    );
    for block in &blocks {
        let text = match block.kind.as_str() {
            "image" => "[图片]",
            "video" => "[视频]",
            _ => block.text.as_deref().unwrap_or_default(),
        };
        let mut blank = true;
        for line in text.trim_matches(['\r', '\n']).lines() {
            if line.trim().is_empty() {
                blank = true;
                continue;
            }
            markdown.push_str(if blank { "\n\n" } else { "\n" });
            markdown.push_str(line);
            blank = false;
        }
    }
    Ok(api::ArticleContent {
        summary: a,
        collected_ms,
        blocks,
        markdown,
    })
}
pub fn article_content(data: &Path, id: &str) -> QueryResult<api::ArticleContent> {
    render(&mut Library::open(data)?, id)
}
pub fn articles_batch(
    data: &Path,
    ids: Option<Vec<String>>,
    filter: Option<api::ArticleQuery>,
    limit: Option<u32>,
) -> QueryResult<api::ArticlesBatchResult> {
    let ids = match (ids, filter) {
        (Some(ids), None) if limit.is_none() && (1..=20).contains(&ids.len()) => ids,
        (None, Some(mut q))
            if q.offset.is_none()
                && q.limit.is_none()
                && (1..=20).contains(&limit.unwrap_or(10)) =>
        {
            q.limit = Some(limit.unwrap_or(10));
            query_articles(data, q)?
                .items
                .into_iter()
                .map(|a| a.id)
                .collect()
        }
        _ => {
            return Err(QueryError::Invalid(
                "请传入 1 至 20 个 ids，或 filter 和可选的 limit（1 至 20），不可同时传入",
            ))
        }
    };
    let mut seen = HashSet::new();
    let mut items = vec![];
    let mut missing_ids = vec![];
    let mut lib = Library::open(data)?;
    for id in ids {
        if !seen.insert(id.clone()) {
            continue;
        }
        match render(&mut lib, &id) {
            Ok(item) => items.push(item),
            Err(QueryError::NotFound) => missing_ids.push(id),
            Err(e) => return Err(e),
        }
    }
    Ok(api::ArticlesBatchResult { items, missing_ids })
}
pub fn latest_metrics_batch(
    data: &Path,
    ids: &[String],
) -> QueryResult<Vec<api::ArticleMetricsEntry>> {
    if !(1..=100).contains(&ids.len()) {
        return Err(QueryError::Invalid("互动查询须提供 1 至 100 个 ID"));
    }
    Ok(Library::open(data)?.latest_metrics(ids)?)
}
pub fn latest_metrics(data: &Path, id: &str) -> QueryResult<Option<api::ArticleLatestMetrics>> {
    let row = latest_metrics_batch(data, &[id.into()])?
        .pop()
        .ok_or(QueryError::Internal)?;
    if row.found {
        Ok(row.metrics)
    } else {
        Err(QueryError::NotFound)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_date_bounds() {
        let start = boundary("2026-01-10", false).unwrap();
        let end = boundary("2026-01-10", true).unwrap();
        assert_eq!(end - start, 86399999);
        assert_eq!(boundary("1970-01-01T08:00:00+08:00", false), Ok(0));
        assert!(boundary("invalid", false).is_err())
    }
}
