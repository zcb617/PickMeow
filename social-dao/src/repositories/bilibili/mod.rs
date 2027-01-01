use crate::{
    db,
    models::{
        bilibili::{
            LatestMetrics, MetricSnapshot, MetricValue, Part, Transcript, Video, VideoSummary,
        },
        ImportResult,
    },
};
use chrono::NaiveDate;
use rusqlite::{params, Connection, Row};
use std::path::Path;

mod archive;
mod lease;
pub use lease::{lease, metrics_lease, Lease};
mod library;
mod metrics;
mod progress;
mod tasks;
#[cfg(test)]
mod tests;

pub struct Bilibili(Connection);

/// One collected part, persisted together with its first metric snapshots.
pub struct Archive<'a> {
    pub video: &'a Video,
    pub part: &'a Part,
    pub transcript: &'a Transcript,
    pub collected_ms: i64,
    pub cover: Option<&'a [u8]>,
    pub snapshots: &'a [MetricSnapshot],
}

const VIDEO: &str = "v.bvid,v.channel_id,v.part_count,
    coalesce((SELECT name FROM bilibili_channel_profiles WHERE channel_id=v.channel_id),v.channel_name),
    v.title,v.source_url,v.published_date,v.duration_ms";
const SUMMARY: &str = "v.favorite_ms IS NOT NULL,v.cover IS NOT NULL,
    views.views,views.observed_ms,likes.likes,likes.observed_ms,comments.comments,comments.observed_ms,
    (SELECT count(*) FROM bilibili_video_parts collected WHERE collected.bvid=v.bvid AND collected.collected_ms IS NOT NULL)";
const LATEST: &str = "FROM bilibili_videos v
    LEFT JOIN bilibili_metrics views ON views.id=(SELECT id FROM bilibili_metrics
        WHERE bvid=v.bvid AND views IS NOT NULL ORDER BY observed_ms DESC,id DESC LIMIT 1)
    LEFT JOIN bilibili_metrics likes ON likes.id=(SELECT id FROM bilibili_metrics
        WHERE bvid=v.bvid AND likes IS NOT NULL ORDER BY observed_ms DESC,id DESC LIMIT 1)
    LEFT JOIN bilibili_metrics comments ON comments.id=(SELECT id FROM bilibili_metrics
        WHERE bvid=v.bvid AND comments IS NOT NULL ORDER BY observed_ms DESC,id DESC LIMIT 1)";

impl Bilibili {
    pub fn open(data: &Path) -> ImportResult<Self> {
        Ok(Self(db::open(data)?))
    }

    pub fn contains(&self, bvid: &str) -> ImportResult<bool> {
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM bilibili_videos WHERE bvid=?1)",
            [bvid],
            |r| r.get(0),
        )?)
    }

    pub fn contains_part(&self, bvid: &str, part: u32) -> ImportResult<bool> {
        Ok(self.0.query_row("SELECT EXISTS(SELECT 1 FROM bilibili_video_parts WHERE bvid=?1 AND part=?2 AND collected_ms IS NOT NULL)", params![bvid, part], |r| r.get(0))?)
    }

    pub fn archived_publications(&self, channel_id: &str) -> ImportResult<Vec<(String, String)>> {
        let mut stmt = self
            .0
            .prepare("SELECT bvid,published_date FROM bilibili_videos WHERE channel_id=?1")?;
        let rows = stmt.query_map([channel_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn video(row: &Row<'_>) -> rusqlite::Result<Video> {
    Ok(Video {
        bvid: row.get(0)?,
        channel_id: row.get(1)?,
        part_count: row.get(2)?,
        channel_name: row.get(3)?,
        title: row.get(4)?,
        url: row.get(5)?,
        published_date: row.get(6)?,
        duration_ms: row.get(7)?,
    })
}

fn value(row: &Row<'_>, col: usize) -> rusqlite::Result<Option<MetricValue>> {
    row.get::<_, Option<i64>>(col)?
        .map(|count| {
            Ok(MetricValue {
                count,
                observed_ms: row.get(col + 1)?,
            })
        })
        .transpose()
}

fn summary(row: &Row<'_>) -> rusqlite::Result<VideoSummary> {
    Ok(VideoSummary {
        video: video(row)?,
        channel_spans: vec![],
        title_spans: vec![],
        favorite: row.get(8)?,
        has_cover: row.get(9)?,
        collected_parts: row.get(16)?,
        metrics: LatestMetrics {
            views: value(row, 10)?,
            likes: value(row, 12)?,
            comments: value(row, 14)?,
        },
    })
}

fn json_column<T: serde::de::DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<T> {
    let text: String = row.get(index)?;
    serde_json::from_str(&text).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn read_date(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<NaiveDate>> {
    row.get::<_, Option<String>>(index)?
        .map(|text| {
            text.parse().map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    index,
                    rusqlite::types::Type::Text,
                    Box::new(e),
                )
            })
        })
        .transpose()
}

fn part(row: &Row<'_>, start: usize) -> rusqlite::Result<Part> {
    Ok(Part {
        part: row.get(start)?,
        title: row.get(start + 1)?,
        url: row.get(start + 2)?,
        duration_ms: row.get(start + 3)?,
    })
}

fn transcript(row: &Row<'_>, start: usize) -> rusqlite::Result<Transcript> {
    Ok(Transcript {
        text: row.get(start)?,
        language: row.get(start + 1)?,
        segments: if matches!(row.get_ref(start + 2)?, rusqlite::types::ValueRef::Null) {
            vec![]
        } else {
            json_column(row, start + 2)?
        },
    })
}
