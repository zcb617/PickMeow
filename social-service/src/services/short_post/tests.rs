use super::*;
use crate::models::short_post::{PostAuthor, PostMetrics, ShortPost};
use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
};

struct TestSource {
    id: &'static str,
    requests: Arc<Mutex<Vec<FetchRequest>>>,
}

impl ShortPostSource for TestSource {
    fn fetch(
        &self,
        request: FetchRequest,
    ) -> Pin<Box<dyn Future<Output = ImportResult<FetchResult>> + Send + '_>> {
        Box::pin(async move {
            self.requests.lock().unwrap().push(request);
            Ok(FetchResult {
                posts: vec![ShortPost {
                    id: self.id.into(),
                    url: "https://x.com/example/status/1".into(),
                    text: "正文".into(),
                    published_ms: 1_000,
                    author: PostAuthor {
                        handle: "Example".into(),
                        name: "示例".into(),
                        url: None,
                    },
                    media: vec![],
                    metrics: PostMetrics::default(),
                    replying_to: None,
                    quote: None,
                    reposted_by: None,
                }],
                warning: None,
            })
        })
    }
}

#[tokio::test]
async fn checks_follow_and_allows_replacing_the_source() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let id = crate::services::account::follow(data, "https://x.com/Example", "", "")?;
    let requests = Arc::new(Mutex::new(Vec::new()));
    let source_a = TestSource {
        id: "A",
        requests: requests.clone(),
    };
    let source_b = TestSource {
        id: "B",
        requests: requests.clone(),
    };
    let service_a = ShortPostService::new(data.into(), Box::new(source_a));
    let service_b = ShortPostService::new(data.into(), Box::new(source_b));

    assert_eq!(
        service_a
            .collect("example", FetchScope::Count(2))
            .await?
            .posts[0]
            .id,
        "A"
    );
    let scope = FetchScope::TimeRange {
        from_ms: 1_000,
        to_ms: 2_000,
    };
    assert_eq!(
        service_b.collect("example", scope.clone()).await?.posts[0].id,
        "B"
    );
    {
        let calls = requests.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].handle, "Example");
        assert_eq!(calls[0].scope, FetchScope::Count(2));
        assert_eq!(calls[1].scope, scope);
    }

    assert!(service_a
        .collect("not_followed", FetchScope::Count(1))
        .await
        .is_err());
    crate::services::account::set_collection_enabled(data, id, false)?;
    assert!(service_a
        .collect("Example", FetchScope::Count(1))
        .await
        .is_err());
    assert_eq!(requests.lock().unwrap().len(), 2);
    Ok(())
}

#[tokio::test]
async fn set_favorite_changes_only_the_selected_top_level_post() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    crate::services::account::follow(data, "https://x.com/Example", "", "")?;
    let post = |id: &str, quote: Option<Box<ShortPost>>| ShortPost {
        id: id.into(),
        url: format!("https://x.com/Example/status/{id}"),
        text: format!("正文 {id}"),
        published_ms: 1_000,
        author: PostAuthor {
            handle: "Example".into(),
            name: "示例".into(),
            url: None,
        },
        media: vec![],
        metrics: PostMetrics::default(),
        replying_to: None,
        quote,
        reposted_by: None,
    };
    let quoted = post("13", None);
    let root = post("12", Some(Box::new(quoted.clone())));
    archive_link(data, "example", Box::new(root.clone()), || {}).await?;
    assert!(set_favorite(data, "13", true).is_err());
    set_favorite(data, "12", true)?;
    set_favorite(data, "12", true)?;
    archive_link(data, "example", Box::new(root), || {}).await?;
    archive_link(data, "example", Box::new(quoted), || {}).await?;
    let posts = list_posts(data)?;
    assert_eq!(posts.iter().filter(|post| post.favorite).count(), 1);
    assert_eq!(posts[0].post.id, "12");
    assert_eq!(posts[0].post.quote.as_ref().unwrap().id, "13");
    assert!(posts[0].favorite);
    assert!(!posts[1].favorite);
    set_favorite(data, "12", false)?;
    set_favorite(data, "12", false)?;
    let posts = list_posts(data)?;
    assert_eq!(posts.len(), 2);
    assert!(posts.iter().all(|post| !post.favorite));
    assert_eq!(posts[0].post.quote.as_ref().unwrap().text, "正文 13");
    Ok(())
}
