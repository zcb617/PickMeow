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
        if let Err(error) = idle(&data, port.as_deref()).await {
            eprintln!("回帖轮询失败：{error}");
        }
        sleep(Duration::from_secs(5)).await;
    }
}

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
    const SIX_HOURS_MS: i64 = 6 * 60 * 60 * 1000;
    replies::candidates(data, &handles, articles, posts, now_ms - SIX_HOURS_MS, 5)
}

async fn idle(data: &Path, port: Option<&Path>) -> ImportResult<()> {
    let (settings, config) = browser::configuration(data)?;
    let mut queue = batch(data, &config.plan, chrono::Utc::now().timestamp_millis())?;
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
            queue = batch(data, &config.plan, chrono::Utc::now().timestamp_millis())?;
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
    published.is_some_and(|ms| at.saturating_sub(ms) > 2 * DAY)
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
