use super::*;
use crate::models::short_post::{PostAuthor, ReplyTarget};

fn sample_post(id: &str, parent: &str, published_ms: i64) -> ShortPost {
    ShortPost {
        id: id.into(),
        url: format!("https://x.com/reader/status/{id}"),
        text: "接着回复".into(),
        published_ms,
        author: PostAuthor {
            handle: "reader".into(),
            name: "读者".into(),
            url: None,
        },
        media: vec![],
        metrics: Default::default(),
        replying_to: Some(ReplyTarget {
            handle: None,
            post_id: Some(parent.into()),
            url: None,
        }),
        quote: None,
        reposted_by: None,
    }
}

#[test]
fn refresh_keeps_parent_and_failed_scans_preserve_count() -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let mut post = sample_post("12", "11", 1);
    save(data, "10", 123, Some(3), false, std::slice::from_ref(&post))?;
    post.metrics.likes = Some(5);
    save(data, "10", 234, Some(4), false, std::slice::from_ref(&post))?;
    let mut invalid = post.clone();
    invalid.replying_to = None;
    post.metrics.likes = Some(8);
    assert!(save(data, "10", 456, Some(5), true, &[post, invalid]).is_err());
    failure(data, "10", 457, "未确认末页")?;
    let db = db::open(data)?;
    let row:(String,i64,i64,String)=db.query_row("SELECT parent_id,json_extract(payload,'$.metrics.likes'),platform_count,error FROM x_replies JOIN x_reply_scans USING(root_id) WHERE root_id='10' AND last_attempt_ms=457 AND finished=0",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
    assert_eq!(row, ("11".into(), 5, 4, "未确认末页".into()));
    assert_eq!(
        db.query_row("SELECT count(*) FROM x_replies", [], |r| r.get::<_, i64>(0))?,
        1
    );
    Ok(())
}

#[test]
fn save_page_persists_independently_of_scan_failure_and_candidates_report_latest_ms(
) -> ImportResult<()> {
    let dir = tempfile::tempdir()?;
    let data = dir.path();
    let db = db::open(data)?;
    db.execute(
        "INSERT INTO short_posts(post_id,payload) VALUES('10',json_object('author',json_object('handle','author'),'published_ms',1))",
        [],
    )?;
    let before = candidates(data, &["author".into()], false, true, 100, 5, 5)?;
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].latest_ms, None);

    save_page(data, "10", &[sample_post("11", "10", 1_000)])?;
    save_page(data, "10", &[sample_post("12", "10", 2_500)])?;
    failure(data, "10", 50, "回帖翻页超时，未确认末页")?;

    let listed = list(data, "10")?;
    assert_eq!(listed.success, Some(false));
    assert_eq!(listed.posts.len(), 2);

    let after = candidates(data, &["author".into()], false, true, 100, 5, 5)?;
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].latest_ms, Some(2_500));

    complete(data, "10", 200, Some(2), true)?;
    let done = list(data, "10")?;
    assert_eq!(done.success, Some(true));
    assert_eq!(done.posts.len(), 2);
    Ok(())
}
