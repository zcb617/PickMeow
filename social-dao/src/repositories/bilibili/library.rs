use super::{part, summary, transcript, Bilibili, LATEST, SUMMARY, VIDEO};
use crate::models::{
    bilibili::{
        Channel, ChannelProfile, CollectedPart, ListQuery, PartDetail, Sort, VideoDetail,
        VideoPart, VideoSummary,
    },
    ImportResult,
};
use crate::name_search::{highlights, is_pinyin_term, name_match};
use rusqlite::{params, OptionalExtension};

fn words(query: &ListQuery) -> Vec<String> {
    query
        .keyword
        .as_deref()
        .unwrap_or_default()
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}
fn sort(sort: Sort) -> &'static str {
    match sort {
        Sort::Published => "v.published_date",
        Sort::Views => "views.views",
        Sort::Likes => "likes.likes",
        Sort::Comments => "comments.comments",
    }
}
const FILTER: &str = "(?2 IS NULL OR v.channel_id=?2)
    AND (?3 IS NULL OR v.published_date>=?3) AND (?4 IS NULL OR v.published_date<=?4)
    AND (NOT ?5 OR v.favorite_ms IS NOT NULL)";

impl Bilibili {
    pub fn list_cards(&self, query: &ListQuery) -> ImportResult<Vec<VideoSummary>> {
        let words = words(query);
        let searching = !words.is_empty();
        let limit = query.limit.map(i64::from).unwrap_or(-1);
        let mut stmt = self.0.prepare(&format!(
            "SELECT {VIDEO},{SUMMARY} {LATEST} WHERE (?1 IS NULL) AND {FILTER}
             ORDER BY {} DESC,v.bvid LIMIT ?6 OFFSET ?7",
            sort(query.sort)
        ))?;
        let mut rows = stmt.query(params![
            Option::<String>::None,
            query.channel_id,
            query.from_date,
            query.to_date,
            query.favorites_only,
            if searching { -1 } else { limit },
            if searching { 0 } else { query.offset }
        ])?;
        let mut results = Vec::new();
        let mut skip = query.offset;
        while results.len() < query.limit.map_or(usize::MAX, |l| l as usize) {
            let Some(row) = rows.next()? else { break };
            if searching {
                let title = row.get_ref(4)?.as_str()?.to_lowercase();
                let name = row.get_ref(3)?.as_str()?.to_lowercase();
                if !words.iter().all(|w| {
                    title.contains(w)
                        || name.contains(w)
                        || name_match(&title, w).is_some()
                        || name_match(&name, w).is_some()
                }) {
                    continue;
                }
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
            }
            let mut item = summary(row)?;
            item.title_spans = highlights(&item.video.title, &words, true);
            item.channel_spans = highlights(&item.video.channel_name, &words, true);
            results.push(item);
        }
        Ok(results)
    }

    // Expand only human-readable names and titles, never transliterate transcripts.
    fn search_terms(&self, words: &[String]) -> ImportResult<Option<String>> {
        if words.is_empty() {
            return Ok(None);
        }
        let mut terms: Vec<_> = words.iter().map(|w| (w, Vec::<String>::new())).collect();
        if words.iter().any(|w| is_pinyin_term(w)) {
            let mut stmt = self.0.prepare("SELECT title FROM bilibili_videos UNION SELECT channel_name FROM bilibili_videos UNION SELECT name FROM bilibili_channel_profiles UNION SELECT part_title FROM bilibili_video_parts")?;
            for name in stmt.query_map([], |r| r.get::<_, String>(0))? {
                let name = name?;
                for (word, names) in &mut terms {
                    if name_match(&name.to_lowercase(), word).is_some() {
                        names.push(name.clone());
                    }
                }
            }
        }
        Ok(Some(serde_json::to_string(&terms)?))
    }

    /// AI-facing list: placeholders never appear, even when their titles match.
    pub fn list(&self, query: &ListQuery) -> ImportResult<Vec<CollectedPart>> {
        let mut stmt = self.0.prepare(&format!(
            "SELECT {VIDEO},{SUMMARY},p.video_id,p.part,p.part_title,p.source_url,p.duration_ms,p.collected_ms
             {LATEST} JOIN bilibili_video_parts p ON p.bvid=v.bvid
             WHERE p.collected_ms IS NOT NULL AND {FILTER}
               AND (?1 IS NULL OR NOT EXISTS(SELECT 1 FROM json_each(?1) word
                   WHERE instr(coalesce(p.search_text,lower(v.title||' '||v.channel_name||' '||p.part_title||' '||p.transcript)),word.value ->> 0)=0
                     AND instr(lower(v.title),word.value ->> 0)=0
                     AND instr(lower(v.channel_name),word.value ->> 0)=0
                     AND instr(lower(p.part_title),word.value ->> 0)=0
                     AND v.title NOT IN (SELECT value FROM json_each(word.value,'$[1]'))
                     AND p.part_title NOT IN (SELECT value FROM json_each(word.value,'$[1]'))
                     AND v.channel_name NOT IN (SELECT value FROM json_each(word.value,'$[1]'))
                     AND NOT EXISTS(SELECT 1 FROM bilibili_channel_profiles profile WHERE profile.channel_id=v.channel_id
                       AND (instr(lower(profile.name),word.value ->> 0)>0 OR profile.name IN (SELECT value FROM json_each(word.value,'$[1]'))))))
             ORDER BY {} DESC,v.bvid,p.part LIMIT ?6 OFFSET ?7",sort(query.sort)
        ))?;
        let rows = stmt.query_map(
            params![
                self.search_terms(&words(query))?,
                query.channel_id,
                query.from_date,
                query.to_date,
                query.favorites_only,
                query.limit.map(i64::from).unwrap_or(-1),
                query.offset
            ],
            |r| {
                Ok(CollectedPart {
                    summary: summary(r)?,
                    video_id: r.get(17)?,
                    part: part(r, 18)?,
                    collected_ms: r.get(22)?,
                })
            },
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Read-only transcript lookup by stable per-part identity.
    pub fn detail(&self, id: &str) -> ImportResult<Option<PartDetail>> {
        Ok(self.0.query_row(&format!(
            "SELECT {VIDEO},{SUMMARY},p.video_id,p.part,p.part_title,p.source_url,p.duration_ms,p.collected_ms,
             p.transcript,p.language,p.segments {LATEST} JOIN bilibili_video_parts p ON p.bvid=v.bvid
             WHERE p.video_id=?1 AND p.collected_ms IS NOT NULL"
        ),[id],|r| Ok(PartDetail { part: CollectedPart { summary:summary(r)?,video_id:r.get(17)?,part:part(r,18)?,collected_ms:r.get(22)? },transcript:transcript(r,23)? })).optional()?)
    }

    /// Desktop detail includes the complete directory and all collection states.
    pub fn video_detail(&self, bvid: &str) -> ImportResult<Option<VideoDetail>> {
        let tx = self.0.unchecked_transaction()?;
        let header = tx
            .query_row(
                &format!("SELECT {VIDEO},{SUMMARY} {LATEST} WHERE v.bvid=?1"),
                [bvid],
                summary,
            )
            .optional()?;
        let Some(summary) = header else {
            return Ok(None);
        };
        let parts = {
            let mut stmt=tx.prepare("SELECT video_id,part,part_title,source_url,duration_ms,collected_ms,transcript,language,segments FROM bilibili_video_parts WHERE bvid=?1 ORDER BY part")?;
            let rows = stmt.query_map([bvid], |r| {
                let collected_ms = r.get::<_, Option<i64>>(5)?;
                Ok(VideoPart {
                    video_id: r.get(0)?,
                    part: part(r, 1)?,
                    transcript: collected_ms.map(|_| transcript(r, 6)).transpose()?,
                    collected_ms,
                })
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        tx.commit()?;
        Ok(Some(VideoDetail { summary, parts }))
    }

    pub fn channels(&self) -> ImportResult<Vec<Channel>> {
        let mut stmt=self.0.prepare("SELECT v.channel_id,coalesce(p.name,v.channel_name) AS name FROM (
            SELECT channel_id,channel_name,row_number() OVER(PARTITION BY channel_id ORDER BY published_date DESC,bvid) AS rank FROM bilibili_videos
            ) v LEFT JOIN bilibili_channel_profiles p ON p.channel_id=v.channel_id WHERE rank=1 ORDER BY name,v.channel_id")?;
        let rows = stmt.query_map([], |r| {
            Ok(Channel {
                id: r.get(0)?,
                name: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_favorite(&self, bvid: &str, enabled: bool) -> ImportResult<()> {
        let changed=self.0.execute("UPDATE bilibili_videos SET favorite_ms=CASE WHEN ?2 THEN coalesce(favorite_ms,CAST(unixepoch('subsec') * 1000 AS INTEGER)) END WHERE bvid=?1",params![bvid,enabled])?;
        if changed == 0 {
            return Err("未找到 B 站稿件".into());
        }
        Ok(())
    }

    pub fn favorite_count(&self) -> ImportResult<u32> {
        Ok(self.0.query_row(
            "SELECT count(*) FROM bilibili_videos WHERE favorite_ms IS NOT NULL",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn cover(&self, bvid: &str) -> ImportResult<Option<Vec<u8>>> {
        self.0
            .query_row(
                "SELECT cover FROM bilibili_videos WHERE bvid=?1",
                [bvid],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| "未找到 B 站稿件".into())
    }

    pub fn save_profile(&self, profile: &ChannelProfile) -> ImportResult<()> {
        self.0.execute(
            "INSERT INTO bilibili_channel_profiles(channel_id,name,avatar_data_url) VALUES(?1,?2,?3)
             ON CONFLICT(channel_id) DO UPDATE SET name=excluded.name,
             avatar_data_url=coalesce(excluded.avatar_data_url,bilibili_channel_profiles.avatar_data_url)",
            params![profile.channel_id,profile.name,profile.avatar_data_url],
        )?;
        Ok(())
    }

    pub fn profile(&self, channel_id: &str) -> ImportResult<Option<ChannelProfile>> {
        Ok(self.0.query_row("SELECT channel_id,name,avatar_data_url FROM bilibili_channel_profiles WHERE channel_id=?1",[channel_id],|r| Ok(ChannelProfile {channel_id:r.get(0)?,name:r.get(1)?,avatar_data_url:r.get(2)?})).optional()?)
    }
}
