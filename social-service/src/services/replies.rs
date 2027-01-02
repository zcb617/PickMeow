use super::{account, browser, interaction::DAY, schedule};
use crate::{
    models::{
        browser::Settings,
        schedule::{CollectionKind, PostCollector},
        ImportResult,
    },
    platforms::x::short_post::xbrowser::BatchWindow,
    repositories::replies,
};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::sleep;

/// External comments are read from one local snapshot, including partial failed scans.
pub fn query_comments(
    data: &Path,
    q: crate::models::api::CommentQuery,
) -> crate::models::api::QueryResult<crate::models::api::CommentPage> {
    use super::query;
    use crate::models::api::{self, QueryError};
    query::id(&q.id)?;
    let limit = q.limit.unwrap_or(50);
    let offset = q.offset.unwrap_or(0);
    query::pagination(limit, q.order.as_deref())?;
    let sort = q.sort.as_deref().unwrap_or("published");
    if !matches!(sort, "published" | "likes") {
        return Err(QueryError::Invalid("排序字段无效"));
    }
    let mut stored = replies::read_external_comments(data, &q.id)?
        .ok_or(QueryError::MediaNotFound("原帖不存在"))?;
    let root_author_handle = query::handle(&stored.root_author);
    let root_key = root_author_handle.to_lowercase();
    let is_author = |p: &crate::models::short_post::ShortPost| {
        query::handle(&p.author.handle).to_lowercase() == root_key
    };
    let authors = query::terms(q.author.as_deref());
    let keyword = q.q.as_deref().unwrap_or_default().trim().to_lowercase();
    stored.comments.retain(|c| {
        let p = &c.post;
        (!q.author_only.unwrap_or(false) || is_author(p))
            && (!q.direct_only.unwrap_or(false) || c.parent_id == q.id)
            && (authors.is_empty() || query::matches_author(&p.author, &authors))
            && p.text.to_lowercase().contains(&keyword)
            && q.min_likes
                .is_none_or(|min| p.metrics.likes.is_some_and(|n| n >= min))
    });
    let asc = q
        .order
        .as_deref()
        .map(|s| s == "asc")
        .unwrap_or(sort == "published");
    stored.comments.sort_by(|a, b| {
        if sort == "published" {
            query::compare(Some(a.post.published_ms), Some(b.post.published_ms), asc).then_with(
                || {
                    if asc {
                        a.post.id.cmp(&b.post.id)
                    } else {
                        b.post.id.cmp(&a.post.id)
                    }
                },
            )
        } else {
            query::compare(a.post.metrics.likes, b.post.metrics.likes, asc)
                .then_with(|| b.post.published_ms.cmp(&a.post.published_ms))
                .then_with(|| b.post.id.cmp(&a.post.id))
        }
    });
    let total = stored.comments.len();
    let items = stored
        .comments
        .into_iter()
        .skip(offset as usize)
        .take(limit as usize)
        .map(|c| {
            let p = c.post;
            api::Comment {
                is_root_author: is_author(&p),
                author: query::author(&p.author),
                published: query::timestamp(p.published_ms),
                metrics: query::metrics(&p.metrics),
                replying_to: p
                    .replying_to
                    .and_then(|r| r.handle)
                    .map(|h| query::handle(&h)),
                id: p.id,
                parent_id: c.parent_id,
                text: p.text,
                published_ms: p.published_ms,
            }
        })
        .collect();
    Ok(api::CommentPage {
        root_id: q.id,
        root_type: stored.root_type,
        root_author_handle,
        scan: stored.scan,
        total,
        limit,
        offset,
        items,
    })
}

#[cfg(test)]
mod tests;

/// 长短文详情共用。只读本地归档，未采集、上次失败和成功空列表分别返回。
pub fn list(data: &Path, id: &str) -> ImportResult<crate::models::short_post::ReplyList> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err("原帖 ID 无效".into());
    }
    replies::list(data, id)
}

/// 仅在浏览器空闲时轮询。普通采集申请浏览器时中止未完成的读取，不提交半页数据。
pub async fn run(data: PathBuf, port: Option<PathBuf>) {
    while !browser::exiting() {
        if let Err(error) = idle(&data, port.as_deref(), chrono::Utc::now).await {
            eprintln!("回帖轮询失败：{error}");
        }
        sleep(Duration::from_secs(5)).await;
    }
}

const INTERVAL_MS: i64 = 6 * (DAY / 24);
const TRACKING_MS: i64 = 18 * (DAY / 24);
// 首次仅在短文回帖数明确超过门槛时立即访问。跳过不生成成功记录或数量基线。
const FIRST_REPLY_THRESHOLD: u32 = 5;

fn batch(
    data: &Path,
    plan: &crate::models::schedule::Plan,
    now_ms: i64,
) -> ImportResult<Vec<replies::Candidate>> {
    let articles = schedule::active(plan, CollectionKind::Articles);
    let posts = schedule::active(plan, CollectionKind::Post)
        && plan.post.collector == PostCollector::XBrowser;
    if !articles && !posts {
        return Ok(Vec::new());
    }
    let handles = account::collectable_accounts(data)?
        .map(|a| a.profile.handle)
        .collect::<Vec<_>>();
    loop {
        let candidates = replies::candidates(
            data,
            &handles,
            articles,
            posts,
            now_ms - INTERVAL_MS,
            FIRST_REPLY_THRESHOLD,
            5,
        )?;
        // 再次入队时距上次采集已超过 6 小时，因此最后 6 小时内成功过的原帖必已到期。
        let (done, queue): (Vec<_>, Vec<_>) = candidates.into_iter().partition(|item| {
            item.published
                .zip(item.last_success_ms)
                .is_some_and(|(start, last)| {
                    last.saturating_sub(start) >= TRACKING_MS - INTERVAL_MS
                })
        });
        if done.is_empty() {
            return Ok(queue);
        }
        let ids = done.iter().map(|item| item.id.as_str()).collect::<Vec<_>>();
        replies::finish_without_scan(data, &ids)?;
        if !queue.is_empty() {
            return Ok(queue);
        }
    }
}

async fn idle(
    data: &Path,
    port: Option<&Path>,
    clock: impl Fn() -> chrono::DateTime<chrono::Utc>,
) -> ImportResult<()> {
    let next_batch = |plan: &crate::models::schedule::Plan| {
        let now = clock();
        if schedule::resting(now) {
            return Ok(Vec::new());
        }
        batch(data, plan, now.timestamp_millis())
    };
    let (settings, config) = browser::configuration(data)?;
    let mut queue = next_batch(&config.plan)?;
    if queue.is_empty() {
        return Ok(());
    }
    let Some(permit) = browser::try_idle(&settings)? else {
        return Ok(());
    };
    let mut window = BatchWindow::default();
    let result = async {
        loop {
            if !poll_batch(data, port, &settings, &permit, &mut window, queue).await? {
                break;
            }
            let (next, config) = browser::configuration(data)?;
            if next != settings || permit.should_yield() {
                break;
            }
            queue = next_batch(&config.plan)?;
            if queue.is_empty() {
                break;
            }
        }
        Ok(())
    }
    .await;
    window.release().await;
    result
}

fn finished(published: Option<i64>, at: i64) -> bool {
    published.is_some_and(|ms| at.saturating_sub(ms) >= TRACKING_MS)
}

async fn poll_batch(
    data: &Path,
    port: Option<&Path>,
    settings: &Settings,
    permit: &browser::Use,
    window: &mut BatchWindow,
    queue: Vec<replies::Candidate>,
) -> ImportResult<bool> {
    let mut progressed = false;
    for item in queue {
        if permit.should_yield() {
            return Ok(false);
        }
        account::require_collectable(data, &item.handle)?;
        if item.id.is_empty() || !item.id.bytes().all(|b| b.is_ascii_digit()) {
            return Err("原帖 ID 无效".into());
        }
        let interrupted = async {
            while !permit.should_yield() {
                sleep(Duration::from_millis(100)).await;
            }
        };
        let result = window
            .replies(
                settings,
                port,
                crate::platforms::x::replies::Query {
                    id: &item.id,
                    previous: item.previous,
                    latest_ms: item.latest_ms,
                },
                interrupted,
                |posts| replies::save_page(data, &item.id, posts),
            )
            .await;
        let at = chrono::Utc::now().timestamp_millis();
        match result {
            Ok(None) => return Ok(false),
            Ok(Some(count)) => {
                replies::complete(data, &item.id, at, count, finished(item.published, at))?;
                progressed = true;
            }
            Err(error) => {
                if permit.should_yield() {
                    return Ok(false);
                }
                replies::failure(data, &item.id, at, &error.to_string())?;
                eprintln!("回帖采集失败：{error}");
            }
        }
    }
    Ok(progressed)
}
