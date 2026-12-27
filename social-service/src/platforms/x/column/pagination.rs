//! Passive UserArticlesTweets responses, drained in request order by CDP.
use super::{Candidate, Scan, BEFORE_WINDOW_RUN};
use serde_json::Value;
use std::collections::HashMap;
use url::Url;

pub(super) fn matches(url: &str) -> bool {
    url.starts_with("https://x.com/i/api/graphql/")
        && url
            .split('?')
            .next()
            .is_some_and(|path| path.ends_with("/UserArticlesTweets"))
}

pub(super) struct Pagination<'a> {
    handle: &'a str,
    from: i64,
    to: i64,
    user: Option<String>,
    bottom: Option<String>,
    seen: HashMap<String, i64>,
    before_window: usize,
    exhausted: bool,
    invalid: bool,
    pub(super) scan: Scan,
}

impl<'a> Pagination<'a> {
    pub(super) fn new(handle: &'a str, from: i64, to: i64) -> Self {
        Self {
            handle,
            from,
            to,
            user: None,
            bottom: None,
            seen: HashMap::new(),
            before_window: 0,
            exhausted: false,
            invalid: false,
            scan: Scan::default(),
        }
    }

    pub(super) fn done(&self) -> bool {
        self.invalid || self.exhausted || self.before_window >= BEFORE_WINDOW_RUN
    }

    pub(super) fn is_empty(&self) -> bool {
        self.seen.is_empty()
    }

    pub(super) fn record(&mut self, url: &str, body: Option<&str>) {
        if !self.invalid && self.parse(url, body).is_none() {
            self.invalid = true;
            self.scan.incomplete =
                Some("专栏分页请求失败或返回数据不连续，未能确认全部文章，请稍后重试".into());
        }
    }

    fn parse(&mut self, url: &str, body: Option<&str>) -> Option<()> {
        let url = Url::parse(url).ok()?;
        let (_, variables) = url.query_pairs().find(|(key, _)| key == "variables")?;
        let vars: Value = serde_json::from_str(&variables).ok()?;
        let user = numeric_id(&vars["userId"])?;
        let cursor = match vars.get("cursor") {
            None | Some(Value::Null) => None,
            Some(value) => Some(value.as_str()?),
        };
        if cursor != self.bottom.as_deref() {
            return None;
        }
        match &self.user {
            Some(previous) if previous != user || cursor.is_none() => return None,
            None => self.user = Some(user.into()),
            _ => (),
        }
        let response: Value = serde_json::from_str(body?).ok()?;
        if response
            .get("errors")
            .is_some_and(|v| !v.as_array().is_some_and(Vec::is_empty))
        {
            return None;
        }
        let result = response.pointer("/data/user/result")?;
        if result.get("rest_id").is_some_and(|id| id != user) {
            return None;
        }
        let instructions = result
            .pointer("/timeline/timeline/instructions")?
            .as_array()?;
        let previous = self.seen.len();
        let mut bottom = None;
        let mut terminated = false;
        let mut added = false;
        for instruction in instructions {
            match instruction["type"].as_str()? {
                "TimelineClearCache" => continue,
                "TimelineTerminateTimeline" => terminated = true,
                "TimelinePinEntry" => self.observe(&instruction["entry"], user, true),
                "TimelineAddEntries" => {
                    added = true;
                    for entry in instruction["entries"].as_array()? {
                        let content = &entry["content"];
                        if content["entryType"] != "TimelineTimelineCursor" {
                            self.observe(entry, user, false);
                            continue;
                        }
                        match content["cursorType"].as_str()? {
                            "Top" => (),
                            "Bottom" if bottom.is_none() => {
                                bottom = Some(content["value"].as_str()?)
                            }
                            _ => return None,
                        }
                    }
                }
                _ => return None,
            }
        }
        if !added && !terminated {
            return None;
        }
        self.bottom = bottom.filter(|v| !v.trim().is_empty()).map(String::from);
        // X may prefetch the empty tail, then request another empty page on scroll.
        self.exhausted = terminated
            || self.bottom.is_none()
            || (cursor.is_some() && self.seen.len() == previous);
        Some(())
    }

    fn observe(&mut self, entry: &Value, user: &str, pinned: bool) {
        let Some((id, ms, repost)) = tweet(entry, user, self.handle) else {
            self.scan.incomplete = Some("专栏中有无法核实的文章，已跳过该条，请稍后重试".into());
            return;
        };
        if let Some(previous) = self.seen.get(id) {
            if *previous != ms {
                self.scan.incomplete = Some("同一篇文章显示了不同的发布时间，请稍后重试".into());
            }
            return;
        }
        if self.exhausted {
            self.invalid = true;
            self.scan.incomplete = Some("专栏结束后又返回了新帖子，请稍后重试".into());
            return;
        }
        // Reposts also count as network progress, but never as coverage of the time window.
        self.seen.insert(id.into(), ms);
        if repost {
            return;
        }
        if !pinned {
            self.scan.oldest = Some(self.scan.oldest.map_or(ms, |last| last.min(ms)));
            self.before_window = if ms < self.from {
                self.before_window + 1
            } else {
                0
            };
        }
        if (self.from..=self.to).contains(&ms) {
            self.scan.candidates.push(Candidate {
                id: id.into(),
                published: ms,
            });
        }
    }
}

fn numeric_id(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 20 && id.bytes().all(|c| c.is_ascii_digit()))
}

fn tweet<'a>(entry: &'a Value, user: &str, handle: &str) -> Option<(&'a str, i64, bool)> {
    if entry["content"]["entryType"] != "TimelineTimelineItem"
        || entry["content"]["itemContent"]["itemType"] != "TimelineTweet"
    {
        return None;
    }
    let result = entry.pointer("/content/itemContent/tweet_results/result")?;
    let (tweet, preview) = match result["__typename"].as_str()? {
        "TweetWithVisibilityResults" => (result.get("tweet")?, false),
        "TweetPreviewDisplay" => (result.get("tweet")?, true),
        "Tweet" => (result, false),
        _ => return None,
    };
    let legacy = &tweet["legacy"];
    let author = tweet.pointer("/core/user_results/result")?;
    let name = author
        .pointer("/core/screen_name")
        .and_then(Value::as_str)
        .or_else(|| author["legacy"]["screen_name"].as_str())?;
    let id = numeric_id(tweet.get("rest_id").or_else(|| legacy.get("id_str"))?)?;
    if !name.eq_ignore_ascii_case(handle)
        || entry["entryId"]
            .as_str()
            .and_then(|v| v.strip_prefix("tweet-"))
            .is_some_and(|v| v != id)
        || author.get("rest_id").is_some_and(|v| v != user)
        || legacy.get("user_id_str").is_some_and(|v| v != user)
        || legacy.get("id_str").is_some_and(|v| v != id)
    {
        return None;
    }
    let created_at = if preview {
        tweet["created_at"].as_str()?
    } else {
        legacy["created_at"].as_str()?
    };
    let ms = chrono::DateTime::parse_from_str(created_at, "%a %b %d %T %z %Y")
        .ok()?
        .timestamp_millis();
    let repost = !preview && !legacy["retweeted_status_result"].is_null();
    // A preview is a candidate. Only the detail page can decide whether it is locked.
    let article = if preview {
        tweet.get("article_preview")
    } else {
        tweet.pointer("/article/article_results/result")
    };
    if !repost && article?.as_object()?.is_empty() {
        return None;
    }
    Some((id, ms, repost))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn url(cursor: Option<&str>) -> String {
        let mut vars = json!({"userId":"42"});
        if let Some(c) = cursor {
            vars["cursor"] = json!(c);
        }
        format!("https://x.com/i/api/graphql/key/UserArticlesTweets?variables={vars}")
    }

    fn post(id: u32, second: u32) -> Value {
        let result = json!({
            "__typename":"Tweet", "rest_id":id.to_string(),
            "legacy":{"created_at":format!("Thu Jan 01 00:00:{second:02} +0000 1970"),"user_id_str":"42"},
            "core":{"user_results":{"result":{"core":{"screen_name":"Alice"}}}},
            "article":{"article_results":{"result":{"preview_text":"Preview"}}}
        });
        json!({"entryId":format!("tweet-{id}"),"content":{"entryType":"TimelineTimelineItem","itemContent":{"itemType":"TimelineTweet","tweet_results":{"result":result}}}})
    }

    fn body(instructions: Value) -> String {
        json!({"data":{"user":{"result":{"timeline":{"timeline":{"instructions":instructions}}}}}})
            .to_string()
    }

    fn page(mut entries: Vec<Value>, next: &str) -> String {
        for kind in ["Top", "Bottom"] {
            entries.push(json!({"content":{"entryType":"TimelineTimelineCursor","cursorType":kind,"value":next}}));
        }
        body(json!([{"type":"TimelineAddEntries","entries":entries}]))
    }

    #[test]
    fn two_articles_then_consecutive_empty_prefetches_stay_exhausted() {
        let mut p = Pagination::new("alice", 1000, 2000);
        p.record(&url(None), Some(&page(vec![post(1, 2), post(2, 1)], "a")));
        assert!(!p.done());
        for (cursor, next) in [("a", "b"), ("b", "c"), ("c", "d")] {
            p.record(&url(Some(cursor)), Some(&page(vec![], next)));
            assert!(p.done() && p.exhausted);
            assert!(p.scan.incomplete.is_none());
            assert_eq!(p.scan.candidates.len(), 2);
        }
        p.record(&url(Some("d")), Some(&page(vec![post(3, 1)], "e")));
        assert!(p.scan.incomplete.is_some());
    }

    #[test]
    fn pagination_deduplicates_overlaps_and_stops_on_no_new_tweets() {
        let mut p = Pagination::new("alice", 1000, 3000);
        p.record(&url(None), Some(&page(vec![post(1, 4), post(2, 3)], "a")));
        p.record(
            &url(Some("a")),
            Some(&page(vec![post(2, 3), post(3, 1)], "b")),
        );
        assert!(!p.done());
        p.record(&url(Some("b")), Some(&page(vec![post(3, 1)], "c")));
        assert!(p.done() && p.scan.incomplete.is_none());
        assert_eq!(
            p.scan
                .candidates
                .iter()
                .map(|v| v.published)
                .collect::<Vec<_>>(),
            [3000, 1000]
        );
    }

    #[test]
    fn empty_add_without_bottom_or_explicit_termination_is_final() {
        for instruction in [
            json!({"type":"TimelineAddEntries","entries":[]}),
            json!({"type":"TimelineTerminateTimeline"}),
        ] {
            let mut p = Pagination::new("alice", 0, 3000);
            p.record(&url(None), Some(&body(json!([instruction]))));
            assert!(p.done() && p.scan.incomplete.is_none() && p.is_empty());
        }
    }

    const RESULT: &str = "/content/itemContent/tweet_results/result";

    #[test]
    fn pins_visibility_wrapper_and_reposts_do_not_distort_coverage() {
        let mut wrapped = post(2, 2);
        let t = wrapped.pointer_mut(RESULT).unwrap();
        t["legacy"]["id_str"] = t.as_object_mut().unwrap().remove("rest_id").unwrap();
        t["core"]["user_results"]["result"] = json!({"legacy":{"screen_name":"ALICE"}});
        *t = json!({"__typename":"TweetWithVisibilityResults","tweet":t});
        let mut repost = post(3, 0);
        let t = repost.pointer_mut(RESULT).unwrap();
        t["legacy"]["retweeted_status_result"] = json!({});
        t["article"] = Value::Null;
        let instructions = json!([
            {"type":"TimelineClearCache"},
            {"type":"TimelinePinEntry","entry":post(1,1)},
            {"type":"TimelinePinEntry","entry":post(4,0)},
            {"type":"TimelineAddEntries","entries":[wrapped,repost]}
        ]);
        let mut p = Pagination::new("alice", 1000, 2000);
        p.record(&url(None), Some(&body(instructions)));
        assert!(p.done() && p.scan.incomplete.is_none());
        assert_eq!(p.scan.oldest, Some(2000));
        assert_eq!(p.scan.candidates.len(), 2);
        assert_eq!(p.scan.candidates[0].id, "1");
    }

    #[test]
    fn local_reordering_resets_the_five_older_articles_run() {
        let mut p = Pagination::new("alice", 22000, 30000);
        let first = [28, 20, 26, 23, 21, 19, 18, 17].map(|s| post(s, s));
        p.record(&url(None), Some(&page(first.into(), "a")));
        assert!(!p.done());
        assert_eq!(p.before_window, 4);
        let second = [17, 22, 16, 15, 14, 13, 12].map(|s| post(s, s));
        p.record(&url(Some("a")), Some(&page(second.into(), "b")));
        assert!(p.done() && !p.exhausted && p.scan.incomplete.is_none());
        assert_eq!(p.before_window, 5);
        assert_eq!(p.scan.candidates.len(), 4);
        assert_eq!(p.scan.oldest, Some(12000));
    }

    #[test]
    fn broken_chain_or_failed_response_never_confirms_coverage() {
        let next = url(Some("a"));
        let empty = page(vec![], "b");
        // CDP maps failed requests and non-200 responses to None.
        for (request, payload) in [
            (next.clone(), None),
            (next.clone(), Some("not JSON")),
            (next.clone(), Some("{}")),
            (next.clone(), Some(r#"{"errors":[{}]}"#)),
            (url(Some("wrong")), Some(empty.as_str())),
            (url(None), Some(&empty)),
            (next.replace("42", "43"), Some(&empty)),
        ] {
            let mut p = Pagination::new("alice", 0, 2000);
            p.record(&url(None), Some(&page(vec![post(1, 1)], "a")));
            p.record(&request, payload);
            assert!(p.done() && p.scan.incomplete.is_some());
            assert_eq!(p.scan.candidates.len(), 1);
        }
    }

    #[test]
    fn malformed_items_preserve_good_candidates_but_prevent_checkpoint() {
        for field in ["article", "legacy", "rest_id", "core"] {
            let mut bad = post(2, 1);
            bad.pointer_mut(RESULT).unwrap()[field] = Value::Null;
            let mut p = Pagination::new("alice", 0, 2000);
            p.record(&url(None), Some(&page(vec![bad, post(1, 1)], "")));
            assert!(p.done() && p.scan.incomplete.is_some());
            assert_eq!(p.scan.candidates.len(), 1);
        }
        let mut p = Pagination::new("alice", 0, 2000);
        p.record(&url(None), Some(&page(vec![post(1, 1), post(1, 2)], "")));
        assert!(p.scan.incomplete.is_some());
    }

    fn preview(id: u32, second: u32) -> Value {
        let result = json!({
            "__typename": "TweetPreviewDisplay",
            "cta": {"title": "Subscribe to unlock"},
            "tweet": {
                "rest_id": id.to_string(),
                "created_at": format!("Thu Jan 01 00:00:{second:02} +0000 1970"),
                "core": {"user_results": {"result": {"rest_id": "42", "core": {"screen_name": "Alice"}}}},
                "article_preview": {"article_id": 900 + id, "title": "Paid", "preview_text": "Preview"}
            }
        });
        json!({"entryId": format!("tweet-{id}"), "content": {"entryType": "TimelineTimelineItem", "itemContent": {"itemType": "TimelineTweet", "tweet_results": {"result": result}}}})
    }

    #[test]
    fn preview_display_enters_candidates_and_counts_before_window() {
        let mut p = Pagination::new("alice", 10000, 20000);
        let entries = vec![
            preview(1, 15),
            post(2, 12),
            preview(3, 9),
            post(4, 8),
            post(5, 7),
            post(6, 6),
            post(7, 5),
        ];
        p.record(&url(None), Some(&page(entries, "a")));
        assert!(p.done() && !p.exhausted && p.scan.incomplete.is_none());
        assert_eq!(p.before_window, 5);
        assert_eq!(p.scan.oldest, Some(5000));
        assert_eq!(
            p.scan
                .candidates
                .iter()
                .map(|v| (v.id.as_str(), v.published))
                .collect::<Vec<_>>(),
            [("1", 15000), ("2", 12000)]
        );
    }

    #[test]
    fn malformed_preview_display_prevents_checkpoint() {
        for field in ["article_preview", "created_at", "rest_id", "core"] {
            let mut bad = preview(2, 1);
            bad.pointer_mut(&format!("{RESULT}/tweet")).unwrap()[field] = Value::Null;
            let mut p = Pagination::new("alice", 0, 2000);
            p.record(&url(None), Some(&page(vec![bad, post(1, 1)], "")));
            assert!(p.done() && p.scan.incomplete.is_some());
            assert_eq!(p.scan.candidates.len(), 1);
        }
        let mut wrong_user = preview(2, 1);
        wrong_user
            .pointer_mut(&format!("{RESULT}/tweet/core/user_results/result"))
            .unwrap()["rest_id"] = json!("99");
        let mut p = Pagination::new("alice", 0, 2000);
        p.record(&url(None), Some(&page(vec![wrong_user, post(1, 1)], "")));
        assert!(p.done() && p.scan.incomplete.is_some());
        assert_eq!(p.scan.candidates.len(), 1);
    }
}
