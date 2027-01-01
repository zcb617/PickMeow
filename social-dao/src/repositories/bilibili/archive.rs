use super::{Archive, Bilibili};
use crate::models::{
    bilibili::{MetricSnapshot, Part, Video},
    ImportResult,
};
use rusqlite::{params, Connection};

fn upsert_video(db: &Connection, video: &Video, cover: Option<&[u8]>) -> ImportResult<bool> {
    let added = db.execute(
        "INSERT INTO bilibili_videos(bvid,channel_id,channel_name,title,published_date,source_url,duration_ms,cover,part_count)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9) ON CONFLICT(bvid) DO NOTHING",
        params![video.bvid,video.channel_id,video.channel_name,video.title,video.published_date,video.url,video.duration_ms,cover.filter(|b| !b.is_empty()),video.part_count],
    )? == 1;
    if !added {
        db.execute(
            "UPDATE bilibili_videos SET channel_name=?2,title=?3,source_url=?4,duration_ms=?5,
                cover=coalesce(?6,cover),part_count=?7 WHERE bvid=?1 AND channel_id=?8",
            params![
                video.bvid,
                video.channel_name,
                video.title,
                video.url,
                video.duration_ms,
                cover.filter(|b| !b.is_empty()),
                video.part_count,
                video.channel_id
            ],
        )?;
        let same_owner: bool = db.query_row(
            "SELECT channel_id=?2 FROM bilibili_videos WHERE bvid=?1",
            params![video.bvid, video.channel_id],
            |r| r.get(0),
        )?;
        if !same_owner {
            return Err("B 站稿件的 UP 主身份不符".into());
        }
    }
    Ok(added)
}

fn upsert_part(db: &Connection, video: &Video, part: &Part) -> ImportResult<()> {
    if part.part == 0 || part.part > video.part_count {
        return Err("B 站分集序号越界".into());
    }
    let id = if part.part == 1 {
        video.bvid.clone()
    } else {
        format!("{}_p{}", video.bvid, part.part)
    };
    db.execute(
        "INSERT INTO bilibili_video_parts(bvid,part,video_id,part_title,source_url,duration_ms)
         VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(bvid,part) DO UPDATE SET
            part_title=excluded.part_title,source_url=excluded.source_url,duration_ms=excluded.duration_ms
         WHERE bilibili_video_parts.collected_ms IS NULL",
        params![video.bvid,part.part,id,part.title,part.url,part.duration_ms],
    )?;
    Ok(())
}

fn count_attempt(
    db: &Connection,
    attempt: Option<(i64, i64)>,
    placeholder: bool,
) -> ImportResult<()> {
    if let Some((task_id, sequence)) = attempt {
        let changed = db.execute(
            "UPDATE bilibili_attempts SET added=added+?3,placeholders_added=placeholders_added+?4
             WHERE task_id=?1 AND sequence=?2 AND status='running'",
            params![task_id, sequence, !placeholder, placeholder],
        )?;
        if changed != 1 {
            return Err("归档所属的 B 站采集项未在运行".into());
        }
    }
    Ok(())
}

impl Bilibili {
    pub fn archive(&self, archive: &Archive<'_>) -> ImportResult<bool> {
        self.archive_for_attempt(archive, None)
    }

    /// Repeated collection keeps the exact original transcript and collection time.
    pub fn archive_for_attempt(
        &self,
        archive: &Archive<'_>,
        attempt: Option<(i64, i64)>,
    ) -> ImportResult<bool> {
        let Archive {
            video,
            part,
            transcript,
            collected_ms,
            cover,
            snapshots,
        } = archive;
        if transcript.text.trim().is_empty() {
            return Err("逐字稿为空，无法归档".into());
        }
        let tx = self.0.unchecked_transaction()?;
        upsert_video(&tx, video, *cover)?;
        upsert_part(&tx, video, part)?;
        // Metadata is queried live; cache only the body so renamed titles do not stay searchable.
        let search = transcript.text.to_lowercase();
        let added = tx.execute(
            "UPDATE bilibili_video_parts SET transcript=?3,language=?4,segments=?5,search_text=?6,collected_ms=?7
             WHERE bvid=?1 AND part=?2 AND collected_ms IS NULL",
            params![video.bvid, part.part, transcript.text, transcript.language, serde_json::to_string(&transcript.segments)?, search, collected_ms],
        )? == 1;
        if added {
            for snapshot in *snapshots {
                super::metrics::insert_metrics(&tx, &video.bvid, snapshot)?;
            }
            count_attempt(&tx, attempt, false)?;
        }
        tx.commit()?;
        Ok(added)
    }

    pub fn save_placeholder(
        &self,
        video: &Video,
        parts: &[Part],
        cover: Option<&[u8]>,
        snapshots: &[MetricSnapshot],
    ) -> ImportResult<bool> {
        self.save_placeholder_for_attempt(video, parts, cover, snapshots, None)
    }

    /// Completes the directory without overwriting any already collected part or favorite.
    pub fn save_placeholder_for_attempt(
        &self,
        video: &Video,
        parts: &[Part],
        cover: Option<&[u8]>,
        snapshots: &[MetricSnapshot],
        attempt: Option<(i64, i64)>,
    ) -> ImportResult<bool> {
        if video.part_count <= 1
            || parts.len() != video.part_count as usize
            || parts
                .iter()
                .enumerate()
                .any(|(i, p)| p.part as usize != i + 1)
        {
            return Err("多 P 稿件的分集目录不完整或序号无效".into());
        }
        let tx = self.0.unchecked_transaction()?;
        let added = upsert_video(&tx, video, cover)?;
        for part in parts {
            upsert_part(&tx, video, part)?;
        }
        if added {
            for snapshot in snapshots {
                super::metrics::insert_metrics(&tx, &video.bvid, snapshot)?;
            }
            count_attempt(&tx, attempt, true)?;
        }
        tx.commit()?;
        Ok(added)
    }
}
