use super::{
    article_image, respond_image, short_post_image, to_bytes, watch, ApiState, Arc, Bytes, Path,
    Response, Semaphore, State,
};
use serde_json::{json, Value};
use std::time::Duration;

async fn text(response: Response) -> String {
    String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}
#[tokio::test]
async fn four_media_permits_are_shared_by_short_post_article_and_mcp_frames() {
    let dir = tempfile::tempdir().unwrap();
    social_service::services::archive::seed_api_fixture(dir.path()).unwrap();
    let media_dir = dir.path().join("采集数据/X短文/100");
    std::fs::create_dir_all(&media_dir).unwrap();
    std::fs::write(media_dir.join("media-local.jpg"), b"\xff\xd8\xffimage").unwrap();
    let post = json!({"id":"100","url":"https://x.com/Alice/status/100","text":"正文","published_ms":1000,
        "author":{"handle":"Alice","name":"作者","url":null},
        "media":[{"kind":"photo","url":"https://pbs.twimg.com/media/local.jpg?name=orig","thumbnail_url":null,"width":1,"height":1,"duration":null}],
        "metrics":{"views":null,"likes":null,"bookmarks":null,"replies":null,"reposts":null,"quotes":null},
        "replying_to":null,"quote":null,"reposted_by":null,
        "local_media":{"https://pbs.twimg.com/media/local.jpg?name=orig":"media-local.jpg"}});
    rusqlite::Connection::open(dir.path().join("library.sqlite"))
        .unwrap()
        .execute(
            "INSERT INTO short_posts(post_id,payload) VALUES('100',?1)",
            [post.to_string()],
        )
        .unwrap();
    let (_token, stop) = watch::channel(Some("fixture-token".into()));
    let state = ApiState {
        data: Arc::new(dir.path().to_owned()),
        streams: Arc::new(Semaphore::new(16)),
        media: Arc::new(Semaphore::new(4)),
        video_tools: Arc::new(Semaphore::new(1)),
        stop,
    };
    // Hold three article-image response bodies plus one short-post response body.
    // All use the same production byte-body path; releasing a body returns its permit.
    let mut bodies = Vec::new();
    for _ in 0..3 {
        let response =
            article_image(State(state.clone()), Ok(Path(("1".into(), "1".into())))).await;
        assert_eq!(response.status(), 200);
        bodies.push(response);
    }
    let short = short_post_image(
        State(state.clone()),
        Ok(Path(("100".into(), "0".into()))),
        "/api/v1/short-posts/100/images/0".parse().unwrap(),
    )
    .await;
    assert_eq!(short.status(), 200);
    bodies.push(short);
    assert_eq!(state.media.available_permits(), 0);
    let blocked = tokio::time::timeout(
        Duration::from_secs(1),
        short_post_image(
            State(state.clone()),
            Ok(Path(("100".into(), "0".into()))),
            "/api/v1/short-posts/100/images/0".parse().unwrap(),
        ),
    )
    .await
    .unwrap();
    assert_eq!(blocked.status(), 503);
    assert!(text(blocked).await.contains("媒体读取并发已满，请稍后重试"));
    let article = article_image(State(state.clone()), Ok(Path(("1".into(), "1".into())))).await;
    assert_eq!(article.status(), 503);
    for name in [
        "get_short_post_image",
        "get_article_image",
        "get_article_video_frames",
    ] {
        let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":{"id":"100","position":0}}});
        let response = tokio::time::timeout(
            Duration::from_secs(1),
            super::super::mcp::handle(State(state.clone()), Bytes::from(request.to_string())),
        )
        .await
        .unwrap();
        let value: Value = serde_json::from_str(&text(response).await).unwrap();
        assert_eq!(value["result"]["isError"], true);
        assert_eq!(
            value["result"]["content"][0]["text"],
            "媒体读取并发已满，请稍后重试"
        );
    }
    bodies.pop();
    assert_eq!(state.media.available_permits(), 1);
    let success = respond_image(state.media.clone(), || Ok(("image/png", vec![1]))).await;
    assert_eq!(success.status(), 200);
    drop(success);
    drop(bodies);
    assert_eq!(state.media.available_permits(), 4);
}
