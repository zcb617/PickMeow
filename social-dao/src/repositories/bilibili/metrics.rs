use super::{read_date, video, Bilibili, VIDEO};
use crate::models::{
    bilibili::{
        LatestMetrics, MetricCandidate, MetricHistory, MetricSnapshot, MetricValue, Metrics,
    },
    ImportResult,
};
use rusqlite::{params, Connection};

pub(super) fn insert_metrics(
    db: &Connection,
    id: &str,
    snapshot: &MetricSnapshot,
) -> ImportResult<bool> {
    let values = &snapshot.values;
    if values.is_empty() {
        return Ok(false);
    }
    Ok(db.execute(
        "INSERT INTO bilibili_metrics(bvid,observed_ms,planned_ms,observed_date,views,likes,comments)
         VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(bvid,planned_ms) DO NOTHING",
        params![
            id,
            snapshot.observed_ms,
            snapshot.planned_ms,
            snapshot.observed_date.map(|date| date.to_string()),
            values.views,
            values.likes,
            values.comments
        ],
    )? == 1)
}

impl Bilibili {
    pub fn save_metrics(&self, id: &str, snapshot: &MetricSnapshot) -> ImportResult<bool> {
        insert_metrics(&self.0, id, snapshot)
    }

    pub fn metric_history(&self, id: &str) -> ImportResult<MetricHistory> {
        if !self.contains(id)? {
            return Err("未找到已归档视频".into());
        }
        let mut stmt = self.0.prepare(
            "SELECT observed_ms,planned_ms,observed_date,views,likes,comments FROM bilibili_metrics
             WHERE bvid=?1 ORDER BY observed_ms DESC,id DESC",
        )?;
        let rows = stmt.query_map([id], |r| {
            Ok(MetricSnapshot {
                observed_ms: r.get(0)?,
                planned_ms: r.get(1)?,
                observed_date: read_date(r, 2)?,
                values: Metrics {
                    views: r.get(3)?,
                    likes: r.get(4)?,
                    comments: r.get(5)?,
                },
            })
        })?;
        let snapshots: Vec<_> = rows.collect::<rusqlite::Result<_>>()?;
        let latest = |field: fn(&Metrics) -> Option<i64>| {
            snapshots.iter().find_map(|s| {
                field(&s.values).map(|count| MetricValue {
                    count,
                    observed_ms: s.observed_ms,
                })
            })
        };
        Ok(MetricHistory {
            latest: LatestMetrics {
                views: latest(|m| m.views),
                likes: latest(|m| m.likes),
                comments: latest(|m| m.comments),
            },
            snapshots,
        })
    }

    /// Inclusive dates; the service applies age/cadence and same-slot rules.
    pub fn metric_candidates(
        &self,
        channel_id: &str,
        from_date: &str,
        to_date: &str,
    ) -> ImportResult<Vec<MetricCandidate>> {
        let mut stmt = self.0.prepare(&format!(
            "SELECT {VIDEO},(SELECT max(planned_ms) FROM bilibili_metrics WHERE bvid=v.bvid),
             (SELECT max(observed_date) FROM bilibili_metrics WHERE bvid=v.bvid)
             FROM bilibili_videos v WHERE v.channel_id=?1 AND v.published_date BETWEEN ?2 AND ?3
             ORDER BY v.published_date DESC,v.bvid"
        ))?;
        let rows = stmt.query_map(params![channel_id, from_date, to_date], |r| {
            Ok(MetricCandidate {
                video: video(r)?,
                last_planned_ms: r.get(8)?,
                last_automatic_date: read_date(r, 9)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
