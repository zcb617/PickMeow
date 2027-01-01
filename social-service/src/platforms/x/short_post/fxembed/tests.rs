use super::*;
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread::{self, JoinHandle},
};

fn status(id: &str, timestamp: i64) -> Value {
    json!({
        "id": id,
        "url": format!("https://x.com/original/status/{id}"),
        "text": format!("正文 {id}"),
        "created_timestamp": timestamp,
        "author": {"screen_name": "original", "name": "原作者"},
        "media": {"all": [{"type": "photo", "url": "https://example.test/photo.jpg"}]},
        "views": 12,
        "likes": 3
    })
}

fn server(responses: Vec<(u16, String)>) -> ImportResult<(Url, JoinHandle<Vec<String>>)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let base = Url::parse(&format!("http://{}/", listener.local_addr()?))?;
    let worker = thread::spawn(move || {
        let mut requests = Vec::new();
        for (code, body) in responses {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&stream);
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                request.push_str(&line);
            }
            requests.push(request);
            write!(
                stream,
                "HTTP/1.1 {code} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
        requests
    });
    Ok((base, worker))
}

fn source(base: Url) -> FxEmbedClient {
    FxEmbedClient {
        base,
        ..FxEmbedClient::new()
    }
}

#[tokio::test]
async fn counts_only_author_posts_and_quotes_across_pages() -> ImportResult<()> {
    let mut reply = status("1", 102);
    reply["replying_to"] =
        json!({"screen_name": "other", "status": "9", "url": "https://x.com/other/status/9"});
    let mut repost = status("2", 101);
    repost["reposted_by"] = json!({"screen_name": "original", "name": "转发者"});
    let mut other = status("8", 99);
    other["author"]["screen_name"] = json!("other");
    other["url"] = json!("https://x.com/other/status/8");
    let mut quote = status("3", 100);
    quote["quote"] = other.clone();
    let first = json!({"results": [reply, repost, other, quote], "cursor": {"bottom": "A+B/="}});
    let second = json!({"results": [quote, status("4", 98), status("5", 97)], "cursor": null});
    let (base, worker) = server(vec![(200, first.to_string()), (200, second.to_string())])?;
    let result = collect(
        &source(base),
        FetchRequest {
            handle: "Original".into(),
            scope: FetchScope::Count(2),
        },
    )
    .await?;
    assert_eq!(result.posts.len(), 2);
    assert_eq!(result.posts[0].id, "3");
    assert_eq!(result.posts[0].quote.as_ref().unwrap().id, "8");
    assert_eq!(result.posts[1].id, "4");
    assert!(result.warning.is_none());
    assert_eq!(result.posts[0].media[0].kind, "photo");
    assert_eq!(result.posts[0].metrics.views, Some(12));
    let requests = worker.join().unwrap();
    assert!(requests[0].starts_with("GET /2/profile/Original/statuses?count=100&with_replies=0 "));
    assert!(requests[0]
        .to_ascii_lowercase()
        .contains("user-agent: social-workspace/0.1"));
    assert!(requests[1].starts_with(
        "GET /2/profile/Original/statuses?count=100&with_replies=0&cursor=A%2BB%2F%3D "
    ));
    Ok(())
}

fn tombstone() -> Value {
    json!({
        "type": "tombstone", "provider": "twitter", "reason": "unavailable",
        "message": "This post is unavailable", "id": "789", "url": "https://x.com/i/status/789"
    })
}

#[tokio::test]
async fn an_unavailable_direct_quote_does_not_drop_the_root() -> ImportResult<()> {
    let mut nested = status("123", 102);
    nested["type"] = json!("status");
    nested["provider"] = json!("twitter");
    nested["quote"] = status("456", 99);
    nested["quote"]["quote"] = tombstone();
    let mut direct = status("2", 101);
    direct["quote"] = tombstone();
    let page = json!({"results": [tombstone(), nested, direct, status("3", 100)]});
    let (base, worker) = server(vec![(200, page.to_string())])?;
    let result = collect(
        &source(base),
        FetchRequest {
            handle: "original".into(),
            scope: FetchScope::Count(3),
        },
    )
    .await?;
    worker.join().unwrap();
    assert!(result.warning.is_none());
    assert_eq!(result.posts.len(), 3);
    assert_eq!(result.posts[0].text, "正文 123");
    let quote = result.posts[0].quote.as_ref().unwrap();
    assert_eq!(quote.text, "正文 456");
    assert!(quote.quote.is_none());
    assert_eq!(result.posts[1].id, "2");
    assert!(result.posts[1].quote.is_none());
    assert_eq!(result.posts[2].id, "3");

    let wrap = |post: Value| json!({"code":200,"status":post}).to_string();
    let LinkedPost::Short(post) = linked_post(&wrap(nested), "original", "123")? else {
        panic!("expected short post")
    };
    assert_eq!(*post, result.posts[0]);
    assert!(linked_post(&wrap(tombstone()), "original", "789").is_err());
    Ok(())
}

#[tokio::test]
async fn ignores_deeper_quote_fields_before_decoding_list_and_link_posts() -> ImportResult<()> {
    let mut rows = Vec::new();
    for (id, deeper) in [
        ("123", None),
        ("124", Some(status("789", 98))),
        (
            "125",
            Some(json!({"type":"status","created_timestamp":"bad"})),
        ),
    ] {
        let mut root = status(id, 100);
        root["type"] = json!("status");
        root["provider"] = json!("twitter");
        let mut direct = status("456", 99);
        direct["is_quote_status"] = json!(true);
        if let Some(deeper) = deeper {
            direct["quote"] = deeper;
        }
        root["quote"] = direct;
        rows.push(root);
    }
    let page = json!({"results":rows});
    let (base, worker) = server(vec![(200, page.to_string())])?;
    let result = collect(
        &source(base),
        FetchRequest {
            handle: "original".into(),
            scope: FetchScope::Count(3),
        },
    )
    .await?;
    assert!(result.warning.is_none());
    assert_eq!(result.posts.len(), 3);
    for (post, raw) in result.posts.iter().zip(rows) {
        let direct = post.quote.as_ref().unwrap();
        assert_eq!(direct.id, "456");
        assert!(direct.quote.is_none());
        let body = json!({"code":200,"status":raw}).to_string();
        let LinkedPost::Short(link) = linked_post(&body, "original", &post.id)? else {
            panic!("expected short post")
        };
        assert_eq!(link.as_ref(), post);
    }
    assert_eq!(worker.join().unwrap().len(), 1);
    Ok(())
}

#[tokio::test]
async fn old_post_with_unavailable_nested_quote_does_not_fail_an_empty_window() -> ImportResult<()>
{
    let mut old = status("1", 99);
    old["quote"] = status("2", 98);
    old["quote"]["quote"] = tombstone();
    let first = json!({"results": [status("3", 100)], "cursor": {"bottom":"next"}});
    let second = json!({"results": [old]});
    let (base, worker) = server(vec![(200, first.to_string()), (200, second.to_string())])?;
    let result = collect(
        &source(base),
        FetchRequest {
            handle: "original".into(),
            scope: FetchScope::TimeRange {
                from_ms: 101_000,
                to_ms: 102_000,
            },
        },
    )
    .await?;
    assert_eq!(worker.join().unwrap().len(), 2);
    assert!(result.posts.is_empty());
    assert!(result.warning.is_none());
    Ok(())
}

#[tokio::test]
async fn malformed_posts_do_not_discard_good_rows_or_claim_complete_coverage() -> ImportResult<()> {
    let mut broken = status("2", 101);
    broken.as_object_mut().unwrap().remove("text");
    let mut broken_quote = status("3", 100);
    broken_quote["quote"] = json!({"type":"status", "id":"456"});
    let first = json!({"results": [status("1", 102), broken, broken_quote, status("4", 99)],
        "cursor": {"bottom":"next"}});
    let second = json!({"results": [status("5", 98)]});
    let bad = json!({"results": [broken]});
    let (base, worker) = server(vec![
        (200, first.to_string()),
        (200, second.to_string()),
        (200, bad.to_string()),
    ])?;
    let source = source(base);
    let fetch = || {
        collect(
            &source,
            FetchRequest {
                handle: "original".into(),
                scope: FetchScope::TimeRange {
                    from_ms: 0,
                    to_ms: 200_000,
                },
            },
        )
    };
    let result = fetch().await?;
    assert_eq!(
        result
            .posts
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>(),
        ["1", "4", "5"]
    );
    assert!(result.warning.unwrap().contains("格式"));
    assert!(fetch().await.unwrap_err().to_string().contains("格式"));
    worker.join().unwrap();
    Ok(())
}

#[tokio::test]
async fn duplicate_ids_and_excessive_nesting_are_isolated_before_decoding() -> ImportResult<()> {
    let mut target = status("123", 100);
    target["type"] = json!("status");
    target["provider"] = json!("twitter");
    let duplicate = target.to_string().replacen('{', r#"{"id":"456","#, 1);
    let link = format!(r#"{{"code":200,"status":{duplicate}}}"#);
    assert!(linked_post(&link, "original", "123").is_err());

    let deep = format!("{}0{}", "[".repeat(140), "]".repeat(140));
    let page = format!(r#"{{"results":[{duplicate},{deep},{}]}}"#, status("7", 99));
    let (base, worker) = server(vec![(200, page)])?;
    let result = collect(
        &source(base),
        FetchRequest {
            handle: "original".into(),
            scope: FetchScope::Count(2),
        },
    )
    .await?;
    worker.join().unwrap();
    assert_eq!(result.posts.len(), 1);
    assert_eq!(result.posts[0].id, "7");
    assert!(result.warning.unwrap().contains("格式"));
    Ok(())
}

#[tokio::test]
async fn time_range_checks_every_page_until_cursor_ends() -> ImportResult<()> {
    let mut reply = status("5", 102);
    reply["replying_to"] = json!({"screen_name":"other", "status":"42"});
    let first = json!({"results": [reply, status("1", 102), status("2", 99)], "cursor": {"bottom": "next"}});
    let second =
        json!({"results": [status("3", 101), status("4", 100)], "cursor": {"bottom": null}});
    let (base, worker) = server(vec![(200, first.to_string()), (200, second.to_string())])?;
    let result = collect(
        &source(base),
        FetchRequest {
            handle: "original".into(),
            scope: FetchScope::TimeRange {
                from_ms: 101_000,
                to_ms: 102_000,
            },
        },
    )
    .await?;
    assert_eq!(worker.join().unwrap().len(), 2);
    assert_eq!(
        result
            .posts
            .iter()
            .map(|post| post.id.as_str())
            .collect::<Vec<_>>(),
        ["1", "3"]
    );
    assert_eq!(result.posts[0].published_ms, 102_000);
    Ok(())
}

#[tokio::test]
async fn expired_author_deadline_prevents_another_page_request() {
    let client = source(Url::parse("http://127.0.0.1:1/").unwrap());
    let result = client.page("Example", Some("next"), Instant::now()).await;
    assert_eq!(result.err().unwrap().to_string(), "短文作者采集超时");
}

#[tokio::test]
async fn repeating_cursor_stops_without_reporting_complete_coverage() -> ImportResult<()> {
    for timestamp in [100, 50] {
        let page =
            json!({"results":[status("1",timestamp)],"cursor":{"bottom":"same"}}).to_string();
        let (base, worker) = server(vec![(200, page.clone()), (200, page)])?;
        let result = collect(
            &source(base),
            FetchRequest {
                handle: "original".into(),
                scope: FetchScope::TimeRange {
                    from_ms: 99_000,
                    to_ms: 105_000,
                },
            },
        )
        .await;
        assert_eq!(worker.join().unwrap().len(), 2);
        if timestamp == 100 {
            let result = result?;
            assert_eq!(result.posts.len(), 1);
            assert!(result.warning.unwrap().contains("分页位置重复"));
        } else {
            assert!(result.unwrap_err().to_string().contains("分页位置重复"));
        }
    }
    Ok(())
}

#[tokio::test]
async fn keeps_previous_page_if_next_request_fails() -> ImportResult<()> {
    let first = json!({"results": [status("1", 102)], "cursor": {"bottom": "next"}});
    let (base, worker) = server(vec![(200, first.to_string()), (503, "unavailable".into())])?;
    let result = collect(
        &source(base),
        FetchRequest {
            handle: "original".into(),
            scope: FetchScope::Count(2),
        },
    )
    .await?;
    worker.join().unwrap();
    assert_eq!(result.posts.len(), 1);
    let message = result.warning.unwrap();
    assert!(message.contains("503"));
    assert!(!message.contains("cursor="));
    Ok(())
}

#[tokio::test]
async fn lookup_classifies_only_the_exact_focal_status_not_a_quote_or_note_tweet(
) -> ImportResult<()> {
    let mut focal = status("123", 100);
    focal["type"] = json!("status");
    focal["provider"] = json!("twitter");
    focal["is_note_tweet"] = json!(true);
    focal["quote"] = status("456", 99);
    focal["quote"]["article"] = json!({"id":"789"});
    let wrap = |post: &Value| json!({"code":200,"status":post}).to_string();
    let short = wrap(&focal);
    focal["article"] = json!({"id":"1000"});
    let article = wrap(&focal);
    focal["article"] = json!(false);
    let malformed = wrap(&focal);
    focal["article"] = json!(null);
    focal["author"]["screen_name"] = json!("other");
    let mismatched = wrap(&focal);
    focal["author"]["screen_name"] = json!("original");
    focal["id"] = json!("456");
    let wrong_id = wrap(&focal);

    let (base, worker) = server(vec![
        (200, short),
        (200, article),
        (200, malformed),
        (200, mismatched),
        (200, wrong_id),
        (404, json!({"code":404,"status":null}).to_string()),
    ])?;
    let source = source(base);
    let LinkedPost::Short(post) = lookup(&source, "Original", "123").await? else {
        panic!("expected short post")
    };
    assert_eq!(post.id, "123");
    assert_eq!(post.quote.unwrap().id, "456");
    assert!(matches!(
        lookup(&source, "Original", "123").await?,
        LinkedPost::Article
    ));
    for _ in 0..4 {
        assert!(lookup(&source, "Original", "123").await.is_err());
    }
    assert!(worker
        .join()
        .unwrap()
        .iter()
        .all(|r| r.starts_with("GET /2/status/123 ")));
    Ok(())
}

#[tokio::test]
async fn author_list_excludes_articles_without_consuming_short_post_count() -> ImportResult<()> {
    let mut article = status("1", 101);
    article["article"] = json!({"id":"2"});
    let page = json!({"results":[article, status("3", 100)], "cursor":null});
    let (base, worker) = server(vec![(200, page.to_string())])?;
    let result = collect(
        &source(base),
        FetchRequest {
            handle: "original".into(),
            scope: FetchScope::Count(1),
        },
    )
    .await?;
    worker.join().unwrap();
    assert_eq!(result.posts[0].id, "3");
    assert!(result.warning.is_none());
    Ok(())
}

#[tokio::test]
async fn rejects_unsafe_target_or_direct_quote_time_and_preserves_valid_page_rows(
) -> ImportResult<()> {
    const UNSAFE_SECONDS: i64 = 9_007_199_254_741;
    let mut valid = status("123", 100);
    valid["type"] = json!("status");
    valid["provider"] = json!("twitter");
    let mut invalid_root = valid.clone();
    invalid_root["created_timestamp"] = json!(UNSAFE_SECONDS);
    let mut invalid_quote = valid.clone();
    invalid_quote["quote"] = status("456", UNSAFE_SECONDS);
    let mut invalid_article = invalid_quote.clone();
    invalid_article["article"] = json!({"id":"300"});
    let responses = [invalid_root.clone(), invalid_quote.clone(), invalid_article]
        .map(|row| (200, json!({"code":200,"status":row}).to_string()));
    let page = json!({"results":[invalid_root, invalid_quote, valid],"cursor":null});
    let (base, worker) = server(
        responses
            .into_iter()
            .chain([(200, page.to_string())])
            .collect(),
    )?;
    let source = source(base);
    for _ in 0..3 {
        assert_eq!(
            lookup(&source, "original", "123")
                .await
                .err()
                .unwrap()
                .to_string(),
            INVALID_POST_TIME
        );
    }
    let posts = collect(
        &source,
        FetchRequest {
            handle: "original".into(),
            scope: FetchScope::TimeRange {
                from_ms: 0,
                to_ms: 200_000,
            },
        },
    )
    .await?;
    worker.join().unwrap();
    assert_eq!(posts.posts.len(), 1);
    assert_eq!(posts.posts[0].published_ms, 100_000);
    assert_eq!(posts.warning.as_deref(), Some(INVALID_POST_TIME));
    assert_eq!(published_ms(8_640_000_000_000), Ok(8_640_000_000_000_000));
    for invalid in [i64::MAX, UNSAFE_SECONDS, 8_640_000_000_001, 0, -1] {
        assert_eq!(published_ms(invalid), Err(INVALID_POST_TIME));
    }
    Ok(())
}
