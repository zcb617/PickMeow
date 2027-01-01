use crate::{
    models::{
        short_post::{PostAuthor, PostMedia, PostMediaFormat, PostMetrics, ReplyTarget, ShortPost},
        ImportResult,
    },
    platforms::x::{post_url, valid_handle},
};
use chrono::DateTime;
use serde_json::Value;

pub(super) struct Page {
    pub entries: Vec<Value>,
    pub end: bool,
}

pub(super) fn parse_page(body: &str) -> ImportResult<Page> {
    const INVALID: &str = "作者列表结构无法识别";
    let root: Value = serde_json::from_str(body).map_err(|_| INVALID)?;
    if root["errors"]
        .as_array()
        .is_some_and(|errors| !errors.is_empty())
    {
        return Err("X 返回错误或限制访问".into());
    }
    let user = &root["data"]["user"]["result"];
    let ops = user["timeline"]["timeline"]["instructions"]
        .as_array()
        .or_else(|| user["timeline_v2"]["timeline"]["instructions"].as_array())
        .ok_or(INVALID)?;
    let mut page = Page {
        entries: vec![],
        end: false,
    };
    let mut recognized = false;
    for op in ops {
        match op["type"].as_str() {
            Some("TimelinePinEntry") => {}
            Some("TimelineTerminateTimeline") => match op["direction"].as_str() {
                Some("Bottom") => page.end = true,
                Some("Top") => {}
                _ => return Err(INVALID.into()),
            },
            Some("TimelineAddEntries") => {
                for entry in op["entries"].as_array().ok_or(INVALID)? {
                    push_entry(&mut page, entry)?;
                }
            }
            Some("TimelineReplaceEntry") => push_entry(&mut page, &op["entry"])?,
            _ => continue,
        }
        recognized = true;
    }
    // No bottom cursor, a top-only termination, and no new tweets do not prove exhaustion.
    if !recognized {
        return Err(INVALID.into());
    }
    Ok(page)
}

fn push_entry(page: &mut Page, entry: &Value) -> ImportResult<()> {
    let content = &entry["content"];
    if !content.is_object() {
        return Err("作者列表含无效条目".into());
    }
    if let Some(items) = content["items"].as_array() {
        for item in items {
            push_item(page, &item["item"]["itemContent"]);
        }
    } else {
        push_item(page, &content["itemContent"]);
    }
    Ok(())
}

fn push_item(page: &mut Page, item: &Value) {
    if item["itemType"] == "TimelineTweet" && item["promotedMetadata"].is_null() {
        page.entries.push(item["tweet_results"]["result"].clone());
    }
}

pub(in crate::platforms::x) fn tweet(value: &Value) -> Option<&Value> {
    let tweet = value.get("tweet").unwrap_or(value);
    match tweet["__typename"].as_str() {
        Some("TweetTombstone" | "TweetUnavailable") => None,
        _ => Some(tweet),
    }
}

fn author_result(tweet: &Value) -> &Value {
    &tweet["core"]["user_results"]["result"]
}

fn author_field<'a>(author: &'a Value, field: &str) -> Option<&'a str> {
    [&author["core"][field], &author["legacy"][field]]
        .into_iter()
        .find_map(|value| value.as_str().filter(|s| !s.trim().is_empty()))
}

pub(super) fn target_post(value: &Value, handle: &str) -> ImportResult<Option<ShortPost>> {
    let Some(root) = tweet(value) else {
        return Ok(None);
    };
    let legacy = &root["legacy"];
    if !root["article"].is_null()
        || !legacy["retweeted_status_result"].is_null()
        || !legacy["in_reply_to_status_id_str"].is_null()
    {
        return Ok(None);
    }
    let author = author_field(author_result(root), "screen_name")
        .filter(|s| valid_handle(s))
        .ok_or("帖子缺少有效作者账号")?;
    if !author.eq_ignore_ascii_case(handle) {
        return Ok(None);
    }
    let mut post = parse_post(root)?;
    // X may return an empty or incomplete quote even when the author's post is intact.
    post.quote = root["quoted_status_result"]
        .get("result")
        .and_then(tweet)
        .and_then(|quoted| parse_post(quoted).ok())
        .map(Box::new);
    Ok(Some(post))
}

fn post_id(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| {
        (1..=20).contains(&s.len()) && !s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit())
    })
}

// Convert only this post; only target_post inspects a direct quote.
pub(in crate::platforms::x) fn parse_post(tweet: &Value) -> ImportResult<ShortPost> {
    let legacy = &tweet["legacy"];
    let id = post_id(&tweet["rest_id"]).ok_or("帖子 ID 无效")?;
    let author = author_result(tweet);
    let handle = author_field(author, "screen_name")
        .filter(|s| valid_handle(s))
        .ok_or("帖子缺少有效作者账号")?;
    let name = author_field(author, "name").ok_or("帖子缺少作者名称")?;
    let published_ms = legacy["created_at"]
        .as_str()
        .and_then(|date| DateTime::parse_from_str(date, "%a %b %d %H:%M:%S %z %Y").ok())
        .map(|at| at.timestamp_millis())
        .filter(|ms| (1..=8_640_000_000_000_000).contains(ms))
        .ok_or("帖子发布时间无效")?;
    let text = tweet["note_tweet"]["note_tweet_results"]["result"]["text"]
        .as_str()
        .or_else(|| legacy["full_text"].as_str())
        .ok_or("帖子缺少正文")?;
    let replying_to = reply_target(legacy);
    let media = legacy["extended_entities"]["media"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(parse_media)
        .collect();
    Ok(ShortPost {
        id: id.to_owned(),
        url: post_url(handle, id),
        text: text.to_owned(),
        published_ms,
        author: PostAuthor {
            handle: handle.to_owned(),
            name: name.to_owned(),
            url: Some(format!("https://x.com/{handle}")),
        },
        media,
        metrics: PostMetrics {
            views: count(&tweet["views"]["count"]),
            likes: count(&legacy["favorite_count"]),
            bookmarks: count(&legacy["bookmark_count"]),
            replies: count(&legacy["reply_count"]),
            reposts: count(&legacy["retweet_count"]),
            quotes: count(&legacy["quote_count"]),
        },
        replying_to,
        quote: None,
        reposted_by: None,
    })
}

pub(in crate::platforms::x) fn count(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| {
        let raw = value.as_str()?;
        if !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit()) {
            raw.parse().ok()
        } else {
            None
        }
    })
}

fn reply_target(legacy: &Value) -> Option<ReplyTarget> {
    let handle = legacy["in_reply_to_screen_name"]
        .as_str()
        .filter(|s| valid_handle(s));
    let id = post_id(&legacy["in_reply_to_status_id_str"]);
    if handle.is_none() && id.is_none() {
        return None;
    }
    Some(ReplyTarget {
        handle: handle.map(str::to_owned),
        post_id: id.map(str::to_owned),
        url: handle.zip(id).map(|(handle, id)| post_url(handle, id)),
    })
}

fn parse_media(value: &Value) -> Option<PostMedia> {
    let kind = value["type"].as_str()?;
    let image = value["media_url_https"].as_str().map(str::to_owned);
    let video = &value["video_info"];
    let (url, thumbnail_url) = match kind {
        "photo" => (image, None),
        "video" | "animated_gif" => {
            let mut record = PostMedia {
                kind: kind.to_owned(),
                url: None,
                thumbnail_url: None,
                width: None,
                height: None,
                duration: None,
            };
            let url = video["variants"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|variant| variant["content_type"] == "video/mp4")
                .filter_map(|variant| {
                    let url = variant["url"].as_str()?;
                    record.url = Some(url.to_owned());
                    let source = super::super::media::source(&record, false)?;
                    (source.format == PostMediaFormat::Mp4)
                        .then(|| (count(&variant["bitrate"]).unwrap_or(0), url))
                })
                .max_by_key(|(bitrate, _)| *bitrate)
                .map(|(_, url)| url.to_owned());
            (url, image)
        }
        _ => return None,
    };
    let dimensions = &value["original_info"];
    Some(PostMedia {
        kind: kind.to_owned(),
        url,
        thumbnail_url,
        width: count(&dimensions["width"]).and_then(|n| u32::try_from(n).ok()),
        height: count(&dimensions["height"]).and_then(|n| u32::try_from(n).ok()),
        duration: count(&video["duration_millis"]).map(|ms| ms as f64 / 1000.0),
    })
}
