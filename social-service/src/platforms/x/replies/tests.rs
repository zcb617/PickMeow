use super::*;
use serde_json::json;

fn item(id: &str, parent: &str, root: &str) -> Value {
    item_at(id, parent, root, "Wed Jan 01 00:00:01 +0000 2025")
}

fn item_at(id: &str, parent: &str, root: &str, created_at: &str) -> Value {
    let mut post = crate::platforms::x::short_post::xbrowser::tests::post(id, "Reader", 1);
    post["legacy"]["conversation_id_str"] = json!(root);
    post["legacy"]["in_reply_to_status_id_str"] = json!(parent);
    post["legacy"]["created_at"] = json!(created_at);
    json!({"itemType":"TimelineTweet","tweet_results":{"result":post}})
}

fn page(entries: Value, end: bool) -> String {
    let mut ops = vec![json!({"type":"TimelineAddEntries","entries":entries})];
    if end {
        ops.push(json!({"type":"TimelineTerminateTimeline","direction":"Bottom"}));
    }
    json!({"data":{"threaded_conversation_with_injections_v2":{"instructions":ops}}}).to_string()
}

#[test]
fn detects_recency_ranking_mode_from_tweet_detail_url() {
    let recency = "https://x.com/i/api/graphql/k/TweetDetail?variables=%7B%22focalTweetId%22%3A%2210%22%2C%22rankingMode%22%3A%22Recency%22%7D";
    let relevance = "https://x.com/i/api/graphql/k/TweetDetail?variables=%7B%22focalTweetId%22%3A%2210%22%2C%22rankingMode%22%3A%22Relevance%22%7D";
    assert!(matches(recency, "10"));
    assert!(is_recency(recency));
    assert!(matches(relevance, "10"));
    assert!(!is_recency(relevance));
}

#[test]
fn only_equal_known_platform_counts_skip_unfinished_threads() -> ImportResult<()> {
    let mut original = item("10", "1", "10");
    original["tweet_results"]["result"]["legacy"]["reply_count"] = json!("8");
    let first = page(
        json!([
            {"content":{"itemContent":original}},
            {"content":{"itemContent":item("11","10","10")}},
            {"content":{"cursorType":"Bottom","value":"next"}}
        ]),
        false,
    );
    for previous in [None, Some(7), Some(8), Some(9)] {
        let mut scan = Scan {
            previous,
            ..Default::default()
        };
        let parsed = scan.parse_page("10", &first, false, None)?;
        assert_eq!(parsed.skipped, previous == Some(8));
        assert_eq!(parsed.done, previous == Some(8));
        assert_eq!(scan.count, Some(8));
        assert_eq!(parsed.posts.is_empty(), previous == Some(8));
    }
    Ok(())
}

#[test]
fn replies_follow_conversation_until_confirmed_end() -> ImportResult<()> {
    let mut scan = Scan::default();
    let first = page(
        json!([
            {"content":{"itemContent":item("10","1","10")}},
            {"content":{"items":[{"item":{"itemContent":item("11","10","10")}}]}},
            {"content":{"cursorType":"Bottom","value":"a"}}
        ]),
        false,
    );
    let p1 = scan.parse_page("10", &first, true, None)?;
    assert!(!p1.done);
    assert_eq!(p1.posts.len(), 1);
    scan.require_progress(&p1)?;

    let more = page(
        json!([{"content":{"cursorType":"ShowMoreThreads","value":"b"}}]),
        false,
    );
    let p2 = scan.parse_page("10", &more, true, None)?;
    assert!(!p2.done);
    scan.require_progress(&p2)?;

    let last = page(
        json!([
            {"content":{"itemContent":item("11","10","10")}},
            {"content":{"itemContent":item("12","11","10")}},
            {"content":{"itemContent":item("13","11","99")}}
        ]),
        true,
    );
    let p3 = scan.parse_page("10", &last, true, None)?;
    assert!(p3.done);
    assert_eq!(p3.posts.len(), 2);
    assert_eq!(
        p3.posts[1].replying_to.as_ref().unwrap().post_id.as_deref(),
        Some("11")
    );

    assert!(scan.require_progress(&p1).is_err());
    let empty_no_cursor = scan.parse_page("10", &page(json!([]), false), true, None)?;
    assert!(scan.require_progress(&empty_no_cursor).is_err());
    assert!(Scan::default().parse_page("10", &last, true, None).is_err());
    Ok(())
}

#[test]
fn recency_stops_after_saving_page_reaching_latest_ms_and_skips_bad_entries() -> ImportResult<()> {
    let mut scan = Scan::default();
    let cutoff = chrono::DateTime::parse_from_str(
        "Wed Jan 01 17:00:00 +0000 2025",
        "%a %b %d %H:%M:%S %z %Y",
    )
    .unwrap()
    .timestamp_millis();

    let broken = json!({"itemType":"TimelineTweet","tweet_results":{"result":{
        "rest_id":"bad",
        "legacy":{"conversation_id_str":"10","in_reply_to_status_id_str":"10"}
    }}});
    let first = page(
        json!([
            {"content":{"itemContent":item_at("10","1","10","Wed Jan 01 10:00:00 +0000 2025")}},
            {"content":{"itemContent":broken}},
            {"content":{"itemContent":item_at("20","10","10","Wed Jan 01 18:00:00 +0000 2025")}},
            {"content":{"cursorType":"Bottom","value":"c1"}}
        ]),
        false,
    );
    // 非 Recency 即使命中旧时间也不早停
    let relevance_page = scan.parse_page("10", &first, false, Some(cutoff + 7_200_000))?;
    assert!(!relevance_page.done);
    assert_eq!(relevance_page.posts.len(), 1);
    assert_eq!(relevance_page.posts[0].id, "20");

    // Recency 下未到水位线继续翻页
    let p1 = scan.parse_page("10", &first, true, Some(cutoff))?;
    assert!(!p1.done);
    assert_eq!(p1.posts.len(), 1);

    // Recency 下本页出现 <= 17:00 的评论，返回整页（含同页新旧评论）并标记 done
    let second = page(
        json!([
            {"content":{"itemContent":item_at("19","10","10","Wed Jan 01 17:30:00 +0000 2025")}},
            {"content":{"itemContent":item_at("18","10","10","Wed Jan 01 16:59:00 +0000 2025")}},
            {"content":{"cursorType":"Bottom","value":"c2"}}
        ]),
        false,
    );
    let p2 = scan.parse_page("10", &second, true, Some(cutoff))?;
    assert!(p2.done);
    assert_eq!(p2.posts.len(), 2);
    Ok(())
}
