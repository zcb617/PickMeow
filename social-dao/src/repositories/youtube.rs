use crate::{
    db,
    models::{
        youtube::{
            Channel, LatestMetrics, ListQuery, MetricCandidate, MetricHistory, MetricSnapshot,
            MetricValue, Metrics, Sort, Transcript, Video, VideoDetail, VideoSummary,
        },
        ImportResult,
    },
    name_search::{highlights, is_pinyin_term, name_match},
};
use chrono::NaiveDate;
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::{
    fs::{self, File, TryLockError},
    path::Path,
};

mod tasks;
#[cfg(test)]
mod tests;

pub struct Youtube(Connection);

pub struct Lease {
    _file: File,
}

/// Channel and link collection share one lease. Manual metric updates run independently.
pub fn lease(data: &Path) -> ImportResult<Option<Lease>> {
    lock(data, "youtube.lock")
}

pub fn metrics_lease(data: &Path) -> ImportResult<Option<Lease>> {
    lock(data, "youtube-metrics.lock")
}

fn lock(data: &Path, name: &str) -> ImportResult<Option<Lease>> {
    fs::create_dir_all(data)?;
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(data.join(name))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(Lease { _file: file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

const VIDEO: &str = "v.video_id,v.channel_id,v.channel_handle_key,
    coalesce((SELECT name FROM youtube_channel_profiles WHERE channel_id=v.channel_id),v.channel_name),v.title,
    v.source_url,v.published_date,v.duration_ms";
const SUMMARY: &str = "v.favorite_ms IS NOT NULL,v.cover IS NOT NULL,
    views.views,views.observed_ms,likes.likes,likes.observed_ms,comments.comments,comments.observed_ms";
const LATEST: &str = "FROM youtube_videos v
    LEFT JOIN youtube_metrics views ON views.id=(SELECT id FROM youtube_metrics
        WHERE video_id=v.video_id AND views IS NOT NULL ORDER BY observed_ms DESC,id DESC LIMIT 1)
    LEFT JOIN youtube_metrics likes ON likes.id=(SELECT id FROM youtube_metrics
        WHERE video_id=v.video_id AND likes IS NOT NULL ORDER BY observed_ms DESC,id DESC LIMIT 1)
    LEFT JOIN youtube_metrics comments ON comments.id=(SELECT id FROM youtube_metrics
        WHERE video_id=v.video_id AND comments IS NOT NULL ORDER BY observed_ms DESC,id DESC LIMIT 1)";

fn video(row: &Row<'_>) -> rusqlite::Result<Video> {
    Ok(Video {
        id: row.get(0)?,
        channel_id: row.get(1)?,
        channel_handle_key: row.get(2)?,
        channel_name: row.get(3)?,
        title: row.get(4)?,
        url: row.get(5)?,
        published_date: row.get(6)?,
        duration_ms: row.get(7)?,
    })
}

fn value(row: &Row<'_>, column: usize) -> rusqlite::Result<Option<MetricValue>> {
    row.get::<_, Option<i64>>(column)?
        .map(|count| {
            Ok(MetricValue {
                count,
                observed_ms: row.get(column + 1)?,
            })
        })
        .transpose()
}

fn summary(row: &Row<'_>) -> rusqlite::Result<VideoSummary> {
    Ok(VideoSummary {
        video: video(row)?,
        channel_spans: Vec::new(),
        title_spans: Vec::new(),
        favorite: row.get(8)?,
        has_cover: row.get(9)?,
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
        .map(|value| {
            value.parse().map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    index,
                    rusqlite::types::Type::Text,
                    Box::new(error),
                )
            })
        })
        .transpose()
}

fn insert_metrics(db: &Connection, id: &str, snapshot: &MetricSnapshot) -> ImportResult<bool> {
    let values = &snapshot.values;
    if values.is_empty() {
        return Ok(false);
    }
    Ok(db.execute(
        "INSERT INTO youtube_metrics(video_id,observed_ms,planned_ms,observed_date,views,likes,comments)
         VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(video_id,planned_ms) DO NOTHING",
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

// SQLite lower() handles ASCII only. Cache a Unicode-lowered string only when needed.
fn unicode_search_text(video: &Video, text: &str) -> Option<String> {
    video
        .title
        .chars()
        .chain(video.channel_name.chars())
        .chain(text.chars())
        .any(|c| !c.is_ascii() && c.to_lowercase().ne(std::iter::once(c)))
        .then(|| format!("{} {} {text}", video.title, video.channel_name).to_lowercase())
}

impl Youtube {
    pub fn open(data: &Path) -> ImportResult<Self> {
        Ok(Self(db::open(data)?))
    }

    pub fn contains(&self, id: &str) -> ImportResult<bool> {
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM youtube_videos WHERE video_id=?1)",
            [id],
            |r| r.get(0),
        )?)
    }

    /// Returns only identity and publication date; no transcript, cover or metrics are read.
    /// An unbound channel needs candidate identities until the scan can confirm its owner.
    pub fn archived_publications(
        &self,
        channel_id: Option<&str>,
    ) -> ImportResult<Vec<(String, String, String)>> {
        let mut stmt = self.0.prepare(match channel_id {
            Some(_) => {
                "SELECT video_id,channel_id,published_date FROM youtube_videos WHERE channel_id=?1"
            }
            None => "SELECT video_id,channel_id,published_date FROM youtube_videos",
        })?;
        let params = rusqlite::params_from_iter(channel_id);
        let rows = stmt.query_map(params, |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// False means the original archive and transcript were kept.
    pub fn archive(
        &self,
        video: &Video,
        transcript: &Transcript,
        cover: Option<&[u8]>,
        snapshots: &[MetricSnapshot],
    ) -> ImportResult<bool> {
        self.archive_for_attempt(video, transcript, cover, snapshots, None)
    }

    /// A newly inserted video and its attempt's count commit together.
    pub fn archive_for_attempt(
        &self,
        video: &Video,
        transcript: &Transcript,
        cover: Option<&[u8]>,
        snapshots: &[MetricSnapshot],
        attempt: Option<(i64, i64)>,
    ) -> ImportResult<bool> {
        if transcript.text.trim().is_empty() {
            return Err("逐字稿为空，无法归档".into());
        }
        let segments = serde_json::to_string(&transcript.segments)?;
        let search_text = unicode_search_text(video, &transcript.text);
        let tx = self.0.unchecked_transaction()?;
        let added = tx.execute(
            "INSERT INTO youtube_videos(video_id,channel_id,channel_handle_key,channel_name,title,
             source_url,published_date,duration_ms,cover,transcript,language,segments,search_text)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
             ON CONFLICT(video_id) DO NOTHING",
            params![
                video.id,
                video.channel_id,
                video.channel_handle_key,
                video.channel_name,
                video.title,
                video.url,
                video.published_date,
                video.duration_ms,
                cover.filter(|b| !b.is_empty()),
                transcript.text,
                transcript.language,
                segments,
                search_text
            ],
        )? == 1;
        if added {
            for snapshot in snapshots {
                insert_metrics(&tx, &video.id, snapshot)?;
            }
            if let Some((task_id, sequence)) = attempt {
                let changed = tx.execute(
                    "UPDATE youtube_attempts SET added=added+1
                     WHERE task_id=?1 AND sequence=?2 AND status='running'",
                    params![task_id, sequence],
                )?;
                if changed != 1 {
                    return Err("归档所属的 YouTube 采集项未在运行".into());
                }
            }
        }
        tx.commit()?;
        Ok(added)
    }

    // Expand each term once per distinct name, never transliterate transcripts.
    // SQL combines literal and phonetic matches before ordering and pagination.
    fn search_terms(&self, words: &[String]) -> ImportResult<Option<String>> {
        if words.is_empty() {
            return Ok(None);
        }
        let mut terms: Vec<_> = words.iter().map(|word| (word, Vec::new())).collect();
        if words.iter().any(|word| is_pinyin_term(word)) {
            let mut stmt = self.0.prepare(
                "SELECT channel_name FROM youtube_videos UNION SELECT name FROM youtube_channel_profiles",
            )?;
            for name in stmt.query_map([], |row| row.get::<_, String>(0))? {
                let name = name?;
                let lower = name.to_lowercase();
                for (word, names) in &mut terms {
                    if name_match(&lower, word).is_some() {
                        names.push(name.clone());
                    }
                }
            }
        }
        Ok(Some(serde_json::to_string(&terms)?))
    }

    pub fn list(&self, query: &ListQuery) -> ImportResult<Vec<VideoSummary>> {
        self.list_videos(query, false)
    }

    pub fn list_cards(&self, query: &ListQuery) -> ImportResult<Vec<VideoSummary>> {
        self.list_videos(query, true)
    }

    fn list_videos(&self, query: &ListQuery, cards_only: bool) -> ImportResult<Vec<VideoSummary>> {
        let sort = match query.sort {
            Sort::Published => "v.published_date",
            Sort::Views => "views.views",
            Sort::Likes => "likes.likes",
            Sort::Comments => "comments.comments",
        };
        let keyword = query.keyword.as_deref().unwrap_or_default().to_lowercase();
        let words = keyword
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let search_cards = cards_only && !words.is_empty();
        let filter = if cards_only {
            "1"
        } else {
            "(?1 IS NULL OR NOT EXISTS (
                 SELECT 1 FROM json_each(?1) word
                 WHERE v.channel_name NOT IN (SELECT value FROM json_each(word.value,'$[1]'))
                   AND NOT EXISTS (SELECT 1 FROM youtube_channel_profiles p WHERE p.channel_id=v.channel_id
                       AND (instr(lower(p.name),word.value ->> 0)>0 OR p.name IN (SELECT value FROM json_each(word.value,'$[1]'))))
                   AND instr(coalesce(v.search_text,lower(v.title||' '||v.channel_name||' '||v.transcript)),word.value ->> 0)=0
             ))"
        };
        let mut stmt = self.0.prepare(&format!(
            "SELECT {VIDEO},{SUMMARY} {LATEST}
             WHERE {filter}
               AND (?2 IS NULL OR v.channel_id=?2)
               AND (?3 IS NULL OR v.published_date>=?3) AND (?4 IS NULL OR v.published_date<=?4)
               AND (NOT ?5 OR v.favorite_ms IS NOT NULL)
             ORDER BY {sort} DESC, v.video_id LIMIT ?6 OFFSET ?7"
        ))?;
        // Card matches are evaluated on the displayed fields, before applying page bounds.
        let limit = query.limit.map(i64::from).unwrap_or(-1);
        let mut rows = stmt.query(params![
            if cards_only {
                None
            } else {
                self.search_terms(&words)?
            },
            query.channel_id,
            query.from_date,
            query.to_date,
            query.favorites_only,
            if search_cards { -1 } else { limit },
            if search_cards { 0 } else { query.offset }
        ])?;
        let mut skip = query.offset;
        let mut results = Vec::new();
        let page_size = query.limit.map_or(usize::MAX, |size| size as usize);
        while results.len() < page_size {
            let Some(row) = rows.next()? else { break };
            if search_cards {
                let channel = row.get_ref(3)?.as_str()?.to_lowercase();
                let title = row.get_ref(4)?.as_str()?.to_lowercase();
                if !words.iter().all(|word| {
                    title.contains(word)
                        || channel.contains(word)
                        || name_match(&title, word).is_some()
                        || name_match(&channel, word).is_some()
                }) {
                    continue;
                }
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
            }
            let mut item = summary(row)?;
            if !words.is_empty() {
                item.channel_spans = highlights(&item.video.channel_name, &words, true);
                if search_cards {
                    item.title_spans = highlights(&item.video.title, &words, true);
                }
            }
            results.push(item);
        }
        Ok(results)
    }

    pub fn channels(&self) -> ImportResult<Vec<Channel>> {
        let mut stmt = self.0.prepare(
            "SELECT v.channel_id,coalesce(p.name,v.channel_name) AS channel_name FROM (
                SELECT channel_id,channel_name,row_number() OVER (
                    PARTITION BY channel_id ORDER BY published_date DESC,video_id) AS rank
                FROM youtube_videos
             ) v LEFT JOIN youtube_channel_profiles p ON p.channel_id=v.channel_id
             WHERE rank=1 ORDER BY channel_name,v.channel_id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Channel {
                id: r.get(0)?,
                name: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn detail(&self, id: &str) -> ImportResult<Option<VideoDetail>> {
        Ok(self
            .0
            .query_row(
                &format!(
                    "SELECT {VIDEO},{SUMMARY},v.transcript,v.language,v.segments {LATEST}
                      WHERE v.video_id=?1"
                ),
                [id],
                |r| {
                    Ok(VideoDetail {
                        summary: summary(r)?,
                        transcript: Transcript {
                            text: r.get(16)?,
                            language: r.get(17)?,
                            segments: json_column(r, 18)?,
                        },
                    })
                },
            )
            .optional()?)
    }

    pub fn set_favorite(&self, id: &str, enabled: bool) -> ImportResult<()> {
        let updated = self.0.execute(
            "UPDATE youtube_videos SET favorite_ms=CASE WHEN ?2
                THEN coalesce(favorite_ms,CAST(unixepoch('subsec') * 1000 AS INTEGER)) END
             WHERE video_id=?1",
            params![id, enabled],
        )?;
        if updated == 0 {
            return Err("未找到已归档视频".into());
        }
        Ok(())
    }

    pub fn favorite_count(&self) -> ImportResult<u32> {
        Ok(self.0.query_row(
            "SELECT count(*) FROM youtube_videos WHERE favorite_ms IS NOT NULL",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn cover(&self, id: &str) -> ImportResult<Option<Vec<u8>>> {
        self.0
            .query_row(
                "SELECT cover FROM youtube_videos WHERE video_id=?1",
                [id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| "未找到已归档视频".into())
    }

    pub fn save_metrics(&self, id: &str, snapshot: &MetricSnapshot) -> ImportResult<bool> {
        insert_metrics(&self.0, id, snapshot)
    }

    pub fn metric_history(&self, id: &str) -> ImportResult<MetricHistory> {
        if !self.contains(id)? {
            return Err("未找到已归档视频".into());
        }
        let mut stmt = self.0.prepare(
            "SELECT observed_ms,planned_ms,observed_date,views,likes,comments FROM youtube_metrics
             WHERE video_id=?1 ORDER BY observed_ms DESC,id DESC",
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
            "SELECT {VIDEO},(SELECT max(planned_ms) FROM youtube_metrics WHERE video_id=v.video_id),
             (SELECT max(observed_date) FROM youtube_metrics WHERE video_id=v.video_id)
             FROM youtube_videos v WHERE v.channel_id=?1 AND v.published_date BETWEEN ?2 AND ?3
             ORDER BY v.published_date DESC,v.video_id"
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

    /// Persists the first tracked window start before external work, even if it fails.
    pub fn anchor_channel(
        &self,
        account_id: i64,
        initial_from_date: NaiveDate,
        now_ms: i64,
    ) -> ImportResult<NaiveDate> {
        self.0
            .query_row(
                "INSERT INTO youtube_channel_sync(account_id,initial_from_date,last_attempt_ms)
             SELECT id,?2,?3 FROM followed_accounts WHERE id=?1 AND platform='youtube'
             ON CONFLICT(account_id) DO UPDATE SET last_attempt_ms=excluded.last_attempt_ms
             RETURNING coalesce(through_date,initial_from_date)",
                params![account_id, initial_from_date.to_string(), now_ms],
                |r| read_date(r, 0),
            )?
            .ok_or_else(|| "缺少 YouTube 频道采集起始日期".into())
    }

    pub fn finish_channel(
        &self,
        account_id: i64,
        through_date: Option<NaiveDate>,
        error: Option<&str>,
    ) -> ImportResult<()> {
        update_channel_progress(&self.0, account_id, through_date, error)
    }
}

fn update_channel_progress(
    db: &Connection,
    account_id: i64,
    through_date: Option<NaiveDate>,
    error: Option<&str>,
) -> ImportResult<()> {
    let changed = db.execute(
        "UPDATE youtube_channel_sync SET last_error=?3,through_date=CASE
             WHEN ?2 IS NOT NULL AND (through_date IS NULL OR through_date<?2) THEN ?2 ELSE through_date END
         WHERE account_id=?1
           AND EXISTS(SELECT 1 FROM followed_accounts WHERE id=?1 AND platform='youtube')",
        params![account_id, through_date.map(|date| date.to_string()), error],
    )?;
    if changed == 0 {
        return Err("未找到频道的采集进度".into());
    }
    Ok(())
}
