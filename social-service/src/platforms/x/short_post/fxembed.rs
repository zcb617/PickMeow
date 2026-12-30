use super::{LinkedPost, ShortPostSource};
use crate::models::{
    short_post::{
        FetchRequest, FetchResult, FetchScope, PostAuthor, PostMedia, PostMetrics, ReplyTarget,
        ShortPost,
    },
    ImportResult,
};
use serde::Deserialize;
use serde_json::value::RawValue;
use social_common::http::Client;
use std::{collections::HashSet, future::Future, pin::Pin};
use tokio::time::{timeout_at, Duration, Instant};
use url::Url;

const PAGE_TIMEOUT: Duration = Duration::from_secs(30);
const AUTHOR_TIMEOUT: Duration = Duration::from_secs(210);

#[derive(Clone)]
pub(crate) struct FxEmbedSource {
    client: Client,
    base: Url,
}

impl FxEmbedSource {
    pub(crate) fn new() -> Self {
        Self {
            client: Client::default(),
            base: Url::parse("https://api.fxtwitter.com/").expect("FxEmbed 地址有效"),
        }
    }

    #[cfg(any(test, debug_assertions, feature = "test-support"))]
    pub(crate) fn with_loopback_fixture(port: std::num::NonZeroU16) -> Self {
        Self {
            base: Url::parse(&format!("http://127.0.0.1:{port}/")).expect("有效回环地址"),
            ..Self::new()
        }
    }

    pub(crate) async fn lookup(&self, handle: &str, id: &str) -> ImportResult<LinkedPost> {
        let url = self.base.join(&format!("2/status/{id}"))?;
        let body = tokio::time::timeout(
            PAGE_TIMEOUT,
            self.client.get(url.as_str(), "social-workspace/0.1"),
        )
        .await
        .map_err(|_| "识别 X 原帖超时")?
        .map_err(|_| "无法读取 X 原帖，未能识别长文或短文")?;
        linked_post(&body, handle, id)
    }

    async fn page(
        &self,
        handle: &str,
        cursor: Option<&str>,
        deadline: Instant,
    ) -> ImportResult<Page> {
        let now = Instant::now();
        if now >= deadline {
            return Err("短文作者采集超时".into());
        }
        let mut url = self.base.join(&format!("2/profile/{handle}/statuses"))?;
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair("count", "100")
                .append_pair("with_replies", "0");
            if let Some(cursor) = cursor {
                query.append_pair("cursor", cursor);
            }
        }
        let body = timeout_at(
            deadline.min(now + PAGE_TIMEOUT),
            self.client.get(url.as_str(), "social-workspace/0.1"),
        )
        .await
        .map_err(|_| "短文请求超时")??;
        Ok(serde_json::from_str(&body)?)
    }

    async fn collect(&self, request: FetchRequest) -> ImportResult<FetchResult> {
        let deadline = Instant::now() + AUTHOR_TIMEOUT;
        let mut posts = Vec::new();
        let mut seen = HashSet::new();
        let mut cursor = None;
        let mut cursors = HashSet::new();
        let mut row_error = None;
        if request.scope == FetchScope::Count(0) {
            return Ok(FetchResult {
                posts,
                warning: None,
            });
        }
        loop {
            let page = match self
                .page(&request.handle, cursor.as_deref(), deadline)
                .await
            {
                Ok(page) => page,
                Err(error) if !posts.is_empty() => {
                    return Ok(FetchResult {
                        posts,
                        warning: Some(fetch_warning(row_error, &error.to_string())),
                    });
                }
                Err(error) => return Err(error),
            };
            for raw in page.results {
                let post = match list_post(&raw, &request.handle) {
                    Ok(Some(post)) => post,
                    Ok(None) => continue,
                    Err(error) => {
                        row_error.get_or_insert(error);
                        continue;
                    }
                };
                let in_scope = match request.scope {
                    FetchScope::TimeRange { from_ms, to_ms } => {
                        (from_ms..=to_ms).contains(&post.published_ms)
                    }
                    FetchScope::Count(_) => true,
                };
                if in_scope && seen.insert(post.id.clone()) {
                    posts.push(post);
                    if let FetchScope::Count(count) = request.scope {
                        if posts.len() >= count {
                            return Ok(FetchResult {
                                posts,
                                warning: row_error.map(str::to_owned),
                            });
                        }
                    }
                }
            }
            cursor = page
                .cursor
                .and_then(|value| value.bottom)
                .filter(|value| !value.is_empty());
            let Some(next) = &cursor else {
                if let (true, Some(error)) = (posts.is_empty(), row_error) {
                    return Err(error.into());
                }
                return Ok(FetchResult {
                    posts,
                    warning: row_error.map(str::to_owned),
                });
            };
            // Repeating a page must not block the remaining authors or advance this one.
            if !cursors.insert(next.clone()) {
                let message = "短文分页位置重复，未取完本轮数据";
                return if posts.is_empty() {
                    Err(message.into())
                } else {
                    Ok(FetchResult {
                        posts,
                        warning: Some(fetch_warning(row_error, message)),
                    })
                };
            }
        }
    }
}

const INVALID_POST_TIME: &str = "短文或引用的发布时间无效，未能完成采集";
// The UI renders these milliseconds as a JavaScript Date, whose range is stricter
// than the integer range of Number. Check before persisting both roots and quotes.
fn published_ms(seconds: i64) -> Result<i64, &'static str> {
    const MAX_DATE_MS: i64 = 8_640_000_000_000_000;
    seconds
        .checked_mul(1_000)
        .filter(|ms| (1..=MAX_DATE_MS).contains(ms))
        .ok_or(INVALID_POST_TIME)
}

fn fetch_warning(row_error: Option<&str>, error: &str) -> String {
    match row_error {
        Some(row) => format!("{row}；{error}"),
        None => error.to_owned(),
    }
}

impl ShortPostSource for FxEmbedSource {
    fn fetch(
        &self,
        request: FetchRequest,
    ) -> Pin<Box<dyn Future<Output = ImportResult<FetchResult>> + Send + '_>> {
        Box::pin(self.collect(request))
    }
}

#[derive(Deserialize)]
struct Lookup {
    code: u16,
    status: Option<Box<RawValue>>,
}

fn linked_post(body: &str, handle: &str, id: &str) -> ImportResult<LinkedPost> {
    let error = "无法确认 X 原帖类型，本次未入库，请检查链接后重试";
    let response: Lookup = serde_json::from_str(body).map_err(|_| error)?;
    let raw = response
        .status
        .as_deref()
        .filter(|_| response.code == 200)
        .ok_or(error)?;
    let entry = Entry::read(raw)
        .map_err(|_| error)?
        .filter(|entry| {
            entry.status.kind.as_deref() == Some("status")
                && entry.status.provider.as_deref() == Some("twitter")
        })
        .ok_or(error)?;
    let status = &entry.status;
    let (url_id, url_handle) = super::super::parse_target(&status.url).map_err(|_| error)?;
    if status.id != id
        || url_id != id
        || !url_handle.eq_ignore_ascii_case(handle)
        || !status
            .author
            .screen_name
            .eq_ignore_ascii_case(handle.trim_start_matches('@'))
        || status.reposted_by.is_some()
    {
        return Err("X 返回的帖子或作者与链接不一致，未入库".into());
    }
    let is_article = status.article.is_some();
    let post = entry.into_post()?;
    if is_article {
        return Ok(LinkedPost::Article);
    }
    Ok(LinkedPost::Short(Box::new(post)))
}

#[derive(Deserialize)]
struct Page {
    // Isolate malformed posts without losing the rest of the page or its cursor.
    results: Vec<Box<RawValue>>,
    cursor: Option<Cursor>,
}

fn list_post(raw: &RawValue, handle: &str) -> Result<Option<ShortPost>, &'static str> {
    Entry::read(raw)
        .map_err(|_| "短文或引用格式异常，已跳过异常帖子，未能完成采集")?
        .filter(|entry| {
            let status = &entry.status;
            status.article.is_none()
                && status.replying_to.is_none()
                && status.reposted_by.is_none()
                && status.author.screen_name.eq_ignore_ascii_case(handle)
        })
        .map(Entry::into_post)
        .transpose()
}

struct Entry {
    status: Status,
    quote: Option<Status>,
}

impl Entry {
    fn read(raw: &RawValue) -> serde_json::Result<Option<Self>> {
        #[derive(Deserialize)]
        struct DirectQuote<'a> {
            #[serde(borrow)]
            quote: Option<&'a RawValue>,
        }

        let Some(status) = visible_status(raw)? else {
            return Ok(None);
        };
        // Only the root reads its quote; a quoted Status skips its own quote field.
        let DirectQuote { quote } = serde_json::from_str(raw.get())?;
        let quote = quote.map(visible_status).transpose()?.flatten();
        Ok(Some(Self { status, quote }))
    }

    fn into_post(self) -> Result<ShortPost, &'static str> {
        let mut post = ShortPost::try_from(self.status)?;
        post.quote = self
            .quote
            .map(|quote| ShortPost::try_from(quote).map(Box::new))
            .transpose()?;
        Ok(post)
    }
}

fn visible_status(raw: &RawValue) -> serde_json::Result<Option<Status>> {
    #[derive(Deserialize)]
    struct Kind {
        #[serde(rename = "type")]
        kind: Option<String>,
    }

    let Kind { kind } = serde_json::from_str(raw.get())?;
    if kind.as_deref() == Some("tombstone") {
        return Ok(None);
    }
    serde_json::from_str(raw.get()).map(Some)
}

#[derive(Deserialize)]
struct Cursor {
    bottom: Option<String>,
}

#[derive(Deserialize)]
struct Status {
    #[serde(rename = "type")]
    kind: Option<String>,
    provider: Option<String>,
    article: Option<ArticleMarker>,
    id: String,
    url: String,
    text: String,
    created_timestamp: i64,
    author: Author,
    media: Option<MediaList>,
    views: Option<u64>,
    likes: Option<u64>,
    bookmarks: Option<u64>,
    replies: Option<u64>,
    reposts: Option<u64>,
    quotes: Option<u64>,
    replying_to: Option<Reply>,
    reposted_by: Option<Author>,
}

#[derive(Deserialize)]
struct ArticleMarker {
    #[serde(rename = "id")]
    _id: String,
}

#[derive(Deserialize)]
struct Author {
    screen_name: String,
    name: String,
    url: Option<String>,
}

#[derive(Deserialize)]
struct MediaList {
    #[serde(default)]
    all: Vec<Media>,
}

#[derive(Deserialize)]
struct Media {
    #[serde(rename = "type")]
    kind: String,
    url: Option<String>,
    thumbnail_url: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    duration: Option<f64>,
}

#[derive(Deserialize)]
struct Reply {
    screen_name: Option<String>,
    status: Option<String>,
    url: Option<String>,
}

impl From<Author> for PostAuthor {
    fn from(value: Author) -> Self {
        Self {
            handle: value.screen_name,
            name: value.name,
            url: value.url,
        }
    }
}

impl From<Media> for PostMedia {
    fn from(value: Media) -> Self {
        Self {
            kind: value.kind,
            url: value.url,
            thumbnail_url: value.thumbnail_url,
            width: value.width,
            height: value.height,
            duration: value.duration,
        }
    }
}

impl TryFrom<Status> for ShortPost {
    type Error = &'static str;

    fn try_from(value: Status) -> Result<Self, Self::Error> {
        Ok(Self {
            id: value.id,
            url: value.url,
            text: value.text,
            published_ms: published_ms(value.created_timestamp)?,
            author: value.author.into(),
            media: value.media.map_or_else(Vec::new, |media| {
                media.all.into_iter().map(Into::into).collect()
            }),
            metrics: PostMetrics {
                views: value.views,
                likes: value.likes,
                bookmarks: value.bookmarks,
                replies: value.replies,
                reposts: value.reposts,
                quotes: value.quotes,
            },
            replying_to: value.replying_to.map(|reply| ReplyTarget {
                handle: reply.screen_name,
                post_id: reply.status,
                url: reply.url,
            }),
            quote: None,
            reposted_by: value.reposted_by.map(Into::into),
        })
    }
}

#[cfg(test)]
mod tests;
