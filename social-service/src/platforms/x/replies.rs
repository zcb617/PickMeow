use super::short_post::xbrowser::{author_delay, count, parse_post, tweet, PAGE_LIMIT, PAGE_STATE};
use crate::models::{short_post::ShortPost, ImportResult};
use serde_json::Value;
use social_common::browser::cdp::Tab;
use std::{collections::HashSet, time::Duration};
use tokio::time::{sleep, timeout, Instant};
use url::Url;

const SWITCH_SORT_LIMIT: Duration = Duration::from_secs(6);
const SCROLL_RETRY: Duration = Duration::from_secs(2);

const CLICK_SORT_BUTTON: &str = r#"(() => {
    const label = /^(Relevant|Most relevant|Recent|Latest|Likes|Most liked|最相关|相关性|最新|最多喜欢|最多点赞|最相關|最多喜歡|関連性の高い順|最新順|いいね数順)$/i;
    const button = [...document.querySelectorAll('main [role=button][aria-haspopup=menu], main button[aria-haspopup=menu]')]
        .find(el => el.getClientRects().length && label.test((el.innerText || '').trim()));
    if (!button) return false;
    button.scrollIntoView({ block: 'center' });
    button.click();
    return true;
})()"#;

const CLICK_RECENT_OPTION: &str = r#"(() => {
    const recent = /^(Recent|Latest|最新|最新順)$/i;
    const item = [...document.querySelectorAll('[role=menuitem], [role=menuitemradio]')]
        .find(el => el.getClientRects().length && recent.test((el.innerText || '').trim()));
    if (!item) return false;
    item.click();
    return true;
})()"#;

const ADVANCE_PAGE: &str = r#"(() => {
    const direct = /^(Show (more |additional )?replies|Show probable spam|显示可能的垃圾信息|显示可能的垃圾内容|显示更多回复|查看更多回复|顯示更多回覆)$/i;
    const shortBtn = /^(Show|显示|顯示)$/i;
    const hint = /(probable spam|additional replies|more replies|offensive content|垃圾信息|垃圾内容|更多回复|更多回覆)/i;
    const buttons = [...document.querySelectorAll('main [role=button], main button')].filter(b => b.getClientRects().length);
    const more = buttons.find(b => {
        const text = (b.innerText || '').trim();
        if (direct.test(text)) return true;
        if (shortBtn.test(text)) {
            const row = b.closest('[data-testid=cellInnerDiv]') || b.parentElement?.parentElement;
            return !!row && hint.test(row.innerText || '');
        }
        return false;
    });
    if (more) {
        more.scrollIntoView({ block: 'center' });
        more.click();
        return true;
    }
    window.scrollTo(0, document.documentElement.scrollHeight);
    return false;
})()"#;

pub(super) fn matches(raw: &str, root: &str) -> bool {
    Url::parse(raw).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("x.com")
            && url.path().ends_with("/TweetDetail")
            && url.query_pairs().any(|(k, v)| {
                k == "variables"
                    && serde_json::from_str::<Value>(&v)
                        .is_ok_and(|vars| vars["focalTweetId"] == root)
            })
    })
}

fn is_recency(raw: &str) -> bool {
    Url::parse(raw).is_ok_and(|url| {
        url.query_pairs().any(|(k, v)| {
            k == "variables"
                && serde_json::from_str::<Value>(&v)
                    .is_ok_and(|vars| vars["rankingMode"] == "Recency")
        })
    })
}

pub(crate) struct Query<'a> {
    pub id: &'a str,
    pub previous: Option<u64>,
    pub latest_ms: Option<i64>,
}

pub(super) async fn read(
    tab: &mut Tab,
    query: Query<'_>,
    mut on_page: impl FnMut(&[ShortPost]) -> ImportResult<()>,
) -> ImportResult<Option<u64>> {
    let id = query.id;
    let previous = query.previous;
    let latest_ms = query.latest_ms;
    let root = id.to_owned();
    tab.watch_responses(move |raw| matches(raw, &root));
    timeout(
        PAGE_LIMIT,
        tab.navigate(&format!("https://x.com/i/status/{id}")),
    )
    .await
    .map_err(|_| "打开原帖超时")??;

    let mut scan = Scan {
        previous,
        ..Default::default()
    };

    let (first_url, first_body) = timeout(PAGE_LIMIT, next_response(tab, false, false))
        .await
        .map_err(|_| "等待原帖回帖响应超时")??;
    let first_is_recency = is_recency(&first_url);
    let first_page = scan.parse_page(id, &first_body, first_is_recency, latest_ms)?;
    if first_page.skipped {
        return Ok(scan.count);
    }
    on_page(&first_page.posts)?;
    if first_page.done {
        return Ok(scan.count);
    }

    if !first_is_recency {
        switch_to_recent(tab).await?;
        scan.cursors.clear();
        let (_, body) = timeout(PAGE_LIMIT, next_response(tab, true, false))
            .await
            .map_err(|_| "切换最新评论排序超时")??;
        let page = scan.parse_page(id, &body, true, latest_ms)?;
        on_page(&page.posts)?;
        if page.done {
            return Ok(scan.count);
        }
        scan.require_progress(&page)?;
    } else {
        scan.require_progress(&first_page)?;
    }

    loop {
        sleep(author_delay()).await;
        let (_, body) = timeout(PAGE_LIMIT, next_response(tab, true, true))
            .await
            .map_err(|_| "回帖翻页超时，未确认末页")??;
        let page = scan.parse_page(id, &body, true, latest_ms)?;
        on_page(&page.posts)?;
        if page.done {
            return Ok(scan.count);
        }
        scan.require_progress(&page)?;
    }
}

async fn switch_to_recent(tab: &mut Tab) -> ImportResult<()> {
    let deadline = Instant::now() + SWITCH_SORT_LIMIT;
    let mut opened = false;
    while Instant::now() < deadline {
        check_blocked(tab).await?;
        if tab.evaluate(CLICK_SORT_BUTTON.to_owned()).await? == true {
            opened = true;
            break;
        }
        sleep(Duration::from_millis(250)).await;
    }
    if !opened {
        return Err("未找到评论排序按钮".into());
    }
    while Instant::now() < deadline {
        check_blocked(tab).await?;
        if tab.evaluate(CLICK_RECENT_OPTION.to_owned()).await? == true {
            return Ok(());
        }
        sleep(Duration::from_millis(200)).await;
    }
    Err("未能切换到最新评论排序".into())
}

async fn check_blocked(tab: &mut Tab) -> ImportResult<()> {
    let state = tab.evaluate(PAGE_STATE.to_owned()).await?;
    if state["blocked"] == true {
        return Err("回帖页面需要登录、验证或访问受限".into());
    }
    Ok(())
}

async fn next_response(
    tab: &mut Tab,
    require_recency: bool,
    scroll: bool,
) -> ImportResult<(String, String)> {
    let mut last_scroll: Option<Instant> = None;
    loop {
        check_blocked(tab).await?;
        if let Some((url, body)) = tab.next_required_response().await {
            if require_recency && !is_recency(&url) {
                continue;
            }
            let body = body.ok_or("回帖响应不可读取")?;
            return Ok((url, body));
        }
        if scroll
            && !tab.responses_pending()
            && last_scroll.is_none_or(|at| at.elapsed() >= SCROLL_RETRY)
        {
            tab.evaluate(ADVANCE_PAGE.to_owned()).await?;
            last_scroll = Some(Instant::now());
        }
        sleep(Duration::from_millis(300)).await;
    }
}

fn module_items(items: &Value) -> impl Iterator<Item = &Value> {
    items
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| &item["item"]["itemContent"])
}

fn tweet_item(item: &Value) -> Option<&Value> {
    if item["itemType"] != "TimelineTweet" || !item["promotedMetadata"].is_null() {
        return None;
    }
    tweet(&item["tweet_results"]["result"])
}

#[cfg(test)]
mod tests;

struct ParsedPage {
    posts: Vec<ShortPost>,
    skipped: bool,
    done: bool,
    bottom: Option<String>,
    module: bool,
}

#[derive(Default)]
struct Scan {
    cursors: HashSet<String>,
    found_root: bool,
    previous: Option<u64>,
    count: Option<u64>,
}

impl Scan {
    fn parse_page(
        &mut self,
        root: &str,
        body: &str,
        recency: bool,
        latest_ms: Option<i64>,
    ) -> ImportResult<ParsedPage> {
        let response: Value = serde_json::from_str(body)?;
        if response["errors"]
            .as_array()
            .is_some_and(|errors| !errors.is_empty())
        {
            return Err("X 返回回帖查询错误".into());
        }
        let instructions = response["data"]["threaded_conversation_with_injections_v2"]
            ["instructions"]
            .as_array()
            .ok_or("缺少原帖讨论列表")?;
        let mut entries = Vec::new();
        let mut end = false;
        let mut bottom = None;
        let mut module = false;
        for instruction in instructions {
            match instruction["type"].as_str() {
                Some("TimelineTerminateTimeline") if instruction["direction"] == "Bottom" => {
                    end = true
                }
                Some("TimelineAddEntries" | "TimelineReplaceEntry") => {
                    for entry in instruction["entries"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .chain(instruction.get("entry"))
                    {
                        let content = &entry["content"];
                        if matches!(
                            content["cursorType"].as_str(),
                            Some("Bottom" | "ShowMoreThreads")
                        ) {
                            bottom = content["value"].as_str().map(str::to_owned);
                        }
                        entries.push(&content["itemContent"]);
                        entries.extend(module_items(&content["items"]));
                    }
                }
                Some("TimelineAddToModule") => {
                    module = true;
                    entries.extend(module_items(&instruction["moduleItems"]));
                }
                _ => {}
            }
        }
        if !self.found_root {
            let original = entries
                .iter()
                .filter_map(|item| tweet_item(item))
                .find(|t| t["rest_id"] == root)
                .ok_or("未读到目标原帖")?;
            self.found_root = true;
            self.count = count(&original["legacy"]["reply_count"]);
            // 仅比较这次原帖响应中的平台数量，未知值不能当作零。
            if self.count.is_some() && self.count == self.previous {
                return Ok(ParsedPage {
                    posts: Vec::new(),
                    skipped: true,
                    done: true,
                    bottom: None,
                    module: false,
                });
            }
        }
        let mut seen = HashSet::new();
        let mut posts = Vec::new();
        for entry in entries {
            if let Some(post) = parse_reply(root, entry) {
                if seen.insert(post.id.clone()) {
                    posts.push(post);
                }
            }
        }
        let reached_cutoff = recency
            && latest_ms.is_some_and(|cutoff| posts.iter().any(|p| p.published_ms <= cutoff));
        Ok(ParsedPage {
            posts,
            skipped: false,
            done: end || reached_cutoff,
            bottom,
            module,
        })
    }

    fn require_progress(&mut self, page: &ParsedPage) -> ImportResult<()> {
        if let Some(cursor) = page.bottom.as_deref().filter(|s| !s.is_empty()) {
            if !self.cursors.insert(cursor.to_owned()) {
                return Err("回帖翻页游标重复".into());
            }
        } else if !page.module {
            return Err("缺少回帖翻页标记，未确认末页".into());
        }
        Ok(())
    }
}

fn parse_reply(root: &str, item: &Value) -> Option<ShortPost> {
    let t = tweet_item(item)?;
    if t["rest_id"] == root {
        return None;
    }
    let legacy = &t["legacy"];
    if legacy["conversation_id_str"] != root
        || legacy["in_reply_to_status_id_str"].is_null()
        || !legacy["retweeted_status_result"].is_null()
    {
        return None;
    }
    let mut post = match parse_post(t) {
        Ok(post) => post,
        Err(error) => {
            eprintln!("跳过无法解析的回帖：{error}");
            return None;
        }
    };
    post.replying_to
        .as_ref()
        .and_then(|r| r.post_id.as_deref())?;
    post.media.clear();
    Some(post)
}
