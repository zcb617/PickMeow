use super::{
    assert_business_error, db, invoke, invoke_json, json, test, DataRoot, WebviewWindowBuilder,
};

#[test]
fn ipc_short_post_library_projects_distinct_posts_and_bounds_media_selection() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_owned();
    let app = crate::mock_ipc()
        .manage(DataRoot(data.clone()))
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let list = || invoke_json(&view, "list_short_posts", json!({}));
    assert_eq!(list().unwrap(), json!([]));
    let db = db::open(&data).unwrap();
    let create = |id: &str, ms| {
        json!({
            "id":id,"url":format!("https://x.com/demo/status/{id}"),
            "author":{"handle":"demo","name":"示例","url":"https://x.com/demo"},
            "text":"第一段\n\n第二段","published_ms":ms,"media":[],
            "metrics":{"views":u64::MAX,"likes":0,"bookmarks":null,"replies":3,"reposts":4,"quotes":5},
            "replying_to":null,"quote":null,"reposted_by":null,
        })
    };
    // list_x_replies({id}): 本地只读，无事件。按发布时间升序，未采集与采集失败不冒充空评论。
    let replies = |id: &str| invoke_json(&view, "list_x_replies", json!({"id":id}));
    assert_business_error(replies("bad").unwrap_err(), "原帖 ID 无效");
    assert_eq!(replies("11").unwrap(), json!({"success":null,"posts":[]}));
    db.execute("INSERT INTO x_reply_scans(root_id) VALUES('11')", [])
        .unwrap();
    assert_eq!(replies("11").unwrap(), json!({"success":true,"posts":[]}));
    for (id, ms) in [("13", 3000), ("12", 2000)] {
        let mut reply = create(id, ms);
        reply["replying_to"] = json!({"handle":"parent","post_id":"11"});
        db.execute(
            "INSERT INTO x_replies(root_id,post_id,parent_id,payload) VALUES('11',?1,'11',?2)",
            [id, &reply.to_string()],
        )
        .unwrap();
    }
    db.execute(
        "UPDATE x_reply_scans SET error='private' WHERE root_id='11'",
        [],
    )
    .unwrap();
    let saved = replies("11").unwrap();
    assert_eq!(saved["success"], false);
    assert_eq!(
        saved["posts"][0],
        json!({"id":"12","publishedMs":2000,"handle":"demo","name":"示例","text":"第一段\n\n第二段","replyingTo":"parent"})
    );
    assert_eq!(saved["posts"][1]["id"], "13");
    assert_eq!(replies("22").unwrap()["posts"], json!([]));
    let mut post = create("1111111111111111111", 1740000000000_i64);
    post["media"] =
        json!([{ "kind":"video", "url":"https://evil.test/secret.mp4", "thumbnail_url":null }]);
    post["quote"] = create("999", 1740000000000_i64);
    post["quote"]["text"] = json!("引用正文");
    post["quote"]["media"] =
        json!([{ "kind":"photo", "url":"https://evil.test/secret.png", "thumbnail_url":null }]);
    for item in [
        post.clone(),
        create("2", 1740000000000_i64),
        create("3", 1730000000000_i64),
        create("4", 1750000000000_i64),
    ] {
        db.execute(
            "INSERT INTO short_posts(post_id,payload) VALUES (?1,?2)",
            [item["id"].as_str().unwrap(), &item.to_string()],
        )
        .unwrap();
    }
    for (account, reposter) in [
        ("worker_a", "Reposter"),
        ("worker_b", "reposter"),
        ("worker_c", "other"),
    ] {
        let id = db.query_row(
            "INSERT INTO followed_accounts(platform,handle,handle_key,display_name,profile_url,is_following,collection_enabled)
             VALUES('x',?1,?1,?1,?1,1,1) RETURNING id", [account], |row| row.get::<_, i64>(0),
        ).unwrap();
        db.execute(
            "INSERT INTO short_post_sources VALUES (?1,?2,?3)",
            (
                post["id"].as_str().unwrap(),
                id,
                json!({"name":reposter,"handle":reposter,"url":null}).to_string(),
            ),
        )
        .unwrap();
    }
    let result = list().unwrap();
    assert_eq!(
        result
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["4", "1111111111111111111", "2", "3"]
    );
    assert_eq!(
        result[1],
        json!({
            "id":"1111111111111111111","publishedMs":1740000000000_i64,"favorite":false,
            "content":{"author":{"name":"示例","handle":"demo"},"text":"第一段\n\n第二段","media":["video"]},
            "quotes":[{"author":{"name":"示例","handle":"demo"},"text":"引用正文","media":["image"]}],
            "reposters":[{"handle":"Reposter","name":"Reposter"},{"handle":"other","name":"other"}],
            "metrics":{"views":"18446744073709551615","likes":"0","bookmarks":null,"replies":"3","reposts":"4"},
        })
    );
    assert_eq!(list().unwrap(), result);

    let id = "1111111111111111111";
    db.execute(
        "INSERT INTO articles(article_id,source_url,author_handle,author_name,title,body,content_state,archive_root,relative_dir)
         VALUES(?1,'https://x.com/demo/status/1111111111111111111','demo','示例','长文','长文正文','full',?2,'归档')",
        [id, data.to_str().unwrap()],
    )
    .unwrap();
    let set = |id, enabled| {
        invoke_json(
            &view,
            "set_short_post_favorite",
            json!({"id":id,"enabled":enabled}),
        )
    };
    let article_favorite =
        || invoke_json(&view, "list_articles", json!({})).unwrap()[0]["favorite"].clone();
    for _ in 0..2 {
        assert!(set(id, true).unwrap().is_null());
    }
    let mut saved = result.clone();
    saved[1]["favorite"] = json!(true);
    assert_eq!(list().unwrap(), saved);
    assert_eq!(set("999", true).unwrap_err()["code"], 500);
    assert_eq!(list().unwrap(), saved);
    assert_eq!(article_favorite(), false);
    assert!(
        invoke_json(&view, "set_favorite", json!({"id":id,"enabled":true}))
            .unwrap()
            .is_null()
    );
    assert!(set(id, false).unwrap().is_null());
    assert_eq!(list().unwrap(), result);
    assert_eq!(article_favorite(), true);

    let media = |id, depth, position, preview| {
        invoke(
            &view,
            "get_short_post_media",
            json!({"id":id,"depth":depth,"position":position,"preview":preview}),
        )
        .unwrap_err()
    };
    assert_eq!(media(id, 0, 0, false), "没有可读取的 X 媒体");
    assert_eq!(media(id, 1, 0, true), "没有可读取的 X 媒体");
    assert_eq!(media(id, 2, 0, true), "未找到引用短文");
    assert_eq!(media(id, 1, 1, true), "未找到短文媒体");
    assert_eq!(media("999", 0, 0, false), "未找到已归档短文");
    assert!(media(id, -1, 0, false)
        .as_str()
        .unwrap()
        .contains("invalid args `depth`"));
    assert!(media(id, 0, 4294967296_i64, false)
        .as_str()
        .unwrap()
        .contains("invalid args `position`"));
    db.execute(
        "UPDATE short_posts SET payload='bad JSON' WHERE post_id='2'",
        [],
    )
    .unwrap();
    assert_business_error(list().unwrap_err(), "无法读取已归档短文");
}
