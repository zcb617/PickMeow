use super::{
    assert_business_error, invoke_json, json, test, DataRoot, Value, WebviewWindowBuilder,
};
use crate::db;

#[test]
fn ipc_follow_commands_flatten_profile_and_check_ids() {
    let dir = tempfile::tempdir().unwrap();
    let app = crate::mock_ipc()
        .manage(DataRoot(dir.path().to_owned()))
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |command, args| invoke_json(&view, command, args);
    let url = "https://x.com/ipcsample";
    assert_eq!(
        call("parse_profile", json!({"url":url})).unwrap(),
        json!({"platform":"x","handle":"ipcsample","url":url})
    );
    assert_eq!(
        call(
            "parse_profile",
            json!({"url":"https://www.youtube.com/@ipcsample"})
        )
        .unwrap()["platform"],
        "youtube"
    );
    assert!(call("parse_profile", json!({"profileUrl":url})).is_err());
    let input = json!({"url":url,"name":"示例","notes":"备注"});
    let id = call("follow", input.clone()).unwrap();
    assert!(id.is_i64());
    assert_business_error(
        call("follow", input).unwrap_err(),
        "已关注该平台账号，请直接编辑",
    );
    let find = |rows: Value| {
        rows.as_array()
            .unwrap()
            .iter()
            .find(|row| row["handle"] == "ipcsample")
            .cloned()
    };
    assert_eq!(
        find(call("list_follows", json!({})).unwrap()).unwrap(),
        json!({"id":id,"platform":"x","handle":"ipcsample","url":url,"name":"示例","notes":"备注","enabled":true})
    );
    assert_eq!(
        find(call("collection_accounts", json!({})).unwrap()).unwrap(),
        json!({"handle":"ipcsample","name":"示例","syllables":["shi","li"]})
    );

    const MAX: i64 = (1 << 53) - 1;
    let db = db::open(dir.path()).unwrap();
    db.execute(
        "UPDATE followed_accounts SET id=?1 WHERE id=?2",
        [MAX, id.as_i64().unwrap()],
    )
    .unwrap();
    assert_eq!(
        find(call("list_follows", json!({})).unwrap()).unwrap()["id"],
        MAX
    );
    assert!(
        call("edit_follow", json!({"id":MAX,"name":"新昵称","notes":""}))
            .unwrap()
            .is_null()
    );
    assert!(
        call("set_collection_enabled", json!({"id":MAX,"enabled":false}))
            .unwrap()
            .is_null()
    );
    let row = find(call("list_follows", json!({})).unwrap()).unwrap();
    assert_eq!(row["name"], "新昵称");
    assert_eq!(row["enabled"], false);
    assert!(find(call("collection_accounts", json!({})).unwrap()).is_none());
    for (command, extra) in [
        ("refresh_youtube_profile", json!({})),
        ("edit_follow", json!({"name":"不会应用","notes":""})),
        ("set_collection_enabled", json!({"enabled":true})),
        ("unfollow", json!({})),
        ("open_profile", json!({})),
    ] {
        for id in [
            json!(MAX + 1),
            json!(-MAX - 1),
            json!(1.5),
            json!("7"),
            Value::Null,
        ] {
            let mut args = extra.clone();
            args["id"] = id;
            let error = call(command, args).unwrap_err();
            assert!(
                error.as_str().unwrap().contains("invalid args `id`"),
                "{command}: {error}"
            );
        }
    }
    db.execute(
        "UPDATE followed_accounts SET id=?1 WHERE id=?2",
        [MAX + 1, MAX],
    )
    .unwrap();
    assert_business_error(
        call("list_follows", json!({})).unwrap_err(),
        "数值超出前端安全整数范围",
    );
    db.execute(
        "UPDATE followed_accounts SET id=?1 WHERE id=?2",
        [MAX, MAX + 1],
    )
    .unwrap();
    assert!(call("unfollow", json!({"id":MAX})).unwrap().is_null());
    assert!(find(call("list_follows", json!({})).unwrap()).is_none());
    assert!(call("open_profile", json!({"id":MAX})).is_err());
}

#[test]
fn ipc_follow_youtube_switch_is_independent_of_x_collection() {
    let dir = tempfile::tempdir().unwrap();
    let app = crate::mock_ipc()
        .manage(DataRoot(dir.path().to_owned()))
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |command, args| invoke_json(&view, command, args).unwrap();
    let x = call(
        "follow",
        json!({"url":"https://x.com/sample","name":"","notes":"","youtubeEnabled":false}),
    );
    let paused = call(
        "follow",
        json!({"url":"https://www.youtube.com/@sample","name":"","notes":""}),
    );
    let enabled = call(
        "follow",
        json!({"url":"https://www.youtube.com/@enabled","name":"","notes":"","youtubeEnabled":true}),
    );
    assert_business_error(
        invoke_json(
            &view,
            "follow",
            json!({"url":"https://www.youtube.com/@Sample","name":"新昵称","notes":"","youtubeEnabled":true}),
        )
        .unwrap_err(),
        "已关注该频道，请直接编辑。",
    );
    let is_enabled = |id| {
        call("list_follows", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap()["enabled"]
            .as_bool()
            .unwrap()
    };
    // Independent of the schedule switch; never launch ytd for X or invalid IDs.
    assert_business_error(
        invoke_json(&view, "refresh_youtube_profile", json!({"id":x})).unwrap_err(),
        "只能刷新已关注的 YouTube 频道",
    );
    assert_eq!(call("youtube_avatars", json!({})), json!({}));
    assert!(is_enabled(x.clone()));
    assert!(!is_enabled(paused.clone()));
    assert!(is_enabled(enabled));
    assert!(call("youtube_channel_id", json!({"accountId":paused})).is_null());
    let channel_id = "UC0000000000000000000000";
    social_dao::repositories::account::Accounts::open(dir.path())
        .unwrap()
        .bind_youtube_channel(paused.as_i64().unwrap(), channel_id)
        .unwrap();
    let follows = call("list_follows", json!({}));
    let linked = follows
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == paused)
        .unwrap();
    assert_eq!(linked["youtubeArchiveId"], channel_id);
    assert_eq!(
        call("youtube_channel_id", json!({"accountId":paused})),
        channel_id
    );
    assert!(invoke_json(&view, "youtube_channel_id", json!({"accountId":x})).is_err());
    assert!(invoke_json(
        &view,
        "youtube_channel_id",
        json!({"accountId":9_007_199_254_740_992_i64})
    )
    .is_err());
    assert!(call(
        "set_collection_enabled",
        json!({"id":paused,"enabled":true})
    )
    .is_null());
    assert!(is_enabled(paused));
    let accounts = call("collection_accounts", json!({}));
    assert_eq!(accounts.as_array().unwrap().len(), 1);
    assert_eq!(accounts[0]["handle"], "sample");
}

// BrowserSettings → schedule, no events: picker returns only a basename or null on
// cancel. No client paths. replace/clear commit with the plan; absent/null keeps it.
#[test]
fn ipc_youtube_cookie_selection() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("登录 cookies.txt");
    std::fs::write(&file, "synthetic-only").unwrap();
    let app = crate::mock_ipc()
        .manage(DataRoot(dir.path().to_owned()))
        .manage(crate::commands::CookieSelection(Some(file.clone())))
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |command, args| invoke_json(&view, command, args);
    let read = || call("collection_settings", json!({})).unwrap();
    let mut args = read();
    args["plan"]["cookieAction"] = json!("replace");
    assert!(call("save_collection_settings", args.clone()).is_err());
    assert_eq!(
        call("select_youtube_cookies", json!({})).unwrap(),
        "登录 cookies.txt"
    );
    assert!(read()["cookieName"].is_null());
    std::fs::remove_file(&file).unwrap();
    assert_eq!(
        call("save_collection_settings", args.clone()).unwrap_err()["code"],
        500
    );
    assert!(read()["cookieName"].is_null());
    std::fs::write(&file, "replacement").unwrap();
    call("save_collection_settings", args.clone()).unwrap();
    assert_eq!(read()["cookieName"], "登录 cookies.txt");
    assert!(!read().to_string().contains(dir.path().to_str().unwrap()));
    call("save_collection_settings", read()).unwrap();
    assert_eq!(read()["cookieName"], "登录 cookies.txt");
    args["plan"]["cookieAction"] = json!("clear");
    args["plan"]["youtube"]["enabled"] = json!(true);
    assert!(call("save_collection_settings", args.clone()).is_err());
    assert_eq!(read()["cookieName"], "登录 cookies.txt");
    args["plan"]["youtube"]["enabled"] = json!(false);
    call("save_collection_settings", args).unwrap();
    assert!(read()["cookieName"].is_null());
    assert_eq!(std::fs::read_to_string(file).unwrap(), "replacement");
}

// Bilibili selection is a separate draft: replace and clear only take effect on save.
#[test]
fn ipc_bilibili_cookie_selection_is_independent_and_atomic() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bilibili.cookies");
    std::fs::write(&file, "synthetic-bilibili").unwrap();
    let app = crate::mock_ipc()
        .manage(DataRoot(dir.path().to_owned()))
        .manage(crate::commands::CookieSelection(Some(file.clone())))
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let read = || invoke_json(&view, "collection_settings", json!({})).unwrap();
    assert_eq!(
        invoke_json(&view, "select_bilibili_cookies", json!({})).unwrap(),
        "bilibili.cookies"
    );
    assert!(read()["bilibiliCookieName"].is_null());
    let mut args = read();
    args["plan"]["bilibiliCookieAction"] = json!("replace");
    invoke_json(&view, "save_collection_settings", args.clone()).unwrap();
    assert_eq!(read()["bilibiliCookieName"], "bilibili.cookies");
    assert!(read()["cookieName"].is_null());
    assert!(!read().to_string().contains(dir.path().to_str().unwrap()));
    args["plan"]["bilibili"]["enabled"] = json!(true);
    args["plan"]["bilibiliCookieAction"] = json!("clear");
    assert!(invoke_json(&view, "save_collection_settings", args.clone()).is_err());
    assert_eq!(read()["bilibiliCookieName"], "bilibili.cookies");
    args["plan"]["bilibili"]["enabled"] = json!(false);
    invoke_json(&view, "save_collection_settings", args).unwrap();
    assert!(read()["bilibiliCookieName"].is_null());
    assert_eq!(std::fs::read_to_string(file).unwrap(), "synthetic-bilibili");
}

#[test]
fn ipc_collection_settings_keep_payload_keys_and_validation() {
    let dir = tempfile::tempdir().unwrap();
    let app = crate::mock_ipc()
        .manage(DataRoot(dir.path().to_owned()))
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let view = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |command, args| invoke_json(&view, command, args);
    let default = json!({"active":"local","localUrl":"http://127.0.0.1:9222","dockerUrl":""});
    assert_eq!(call("browser_settings", json!({})).unwrap(), default);
    assert_eq!(
        call("collection_settings", json!({})).unwrap(),
        json!({"settings":default,"plan":{
            "enabled":false,"times":[],"scope":["Articles","post"],
            "post":{"enabled":false,"interval":1,"unit":"hours","collector":"fxembed","batchSize":20},
            "youtube":{"enabled":false,"times":[],"poToken":false,"useGpu":false},
            "bilibili":{"enabled":false,"times":[],"useGpu":false}
        }})
    );
    let settings = json!({"active":"docker","localUrl":"http://127.0.0.1:9222","dockerUrl":"http://127.0.0.1:9223"});
    let args = json!({"settings":settings,"plan":{
        "enabled":true,"times":["17:00","05:00"],"scope":["post"],
        "post":{"enabled":true,"interval":15,"unit":"minutes"}
    }});
    assert!(call("save_collection_settings", args.clone())
        .unwrap()
        .is_null());
    let saved = json!({"settings":settings,"plan":{
        "enabled":true,"times":["05:00","17:00"],"scope":["post"],
        "post":{"enabled":true,"interval":15,"unit":"minutes","collector":"fxembed","batchSize":20},
        "youtube":{"enabled":false,"times":[],"poToken":false,"useGpu":false},
        "bilibili":{"enabled":false,"times":[],"useGpu":false}
    }});
    assert_eq!(call("collection_settings", json!({})).unwrap(), saved);
    assert_eq!(call("browser_settings", json!({})).unwrap(), settings);
    assert!(call("save_collection_settings", json!({"request":args})).is_err());
    for scope in [json!([]), json!(["articles"]), json!(["Post"]), json!(null)] {
        let mut bad = args.clone();
        bad["plan"]["scope"] = scope;
        assert!(call("save_collection_settings", bad).is_err());
    }
    for (key, value) in [
        ("interval", json!(0)),
        ("interval", json!(-1)),
        ("interval", json!(1.5)),
        ("batchSize", json!(-1)),
        ("batchSize", json!(1.5)),
        ("batchSize", json!(4294967296_u64)),
        ("batchSize", json!("20")),
        ("batchSize", json!(null)),
        ("unit", json!("days")),
        ("enabled", json!(null)),
        ("collector", json!("XBROWSER")),
        ("collector", json!(null)),
    ] {
        let mut bad = args.clone();
        bad["plan"]["post"][key] = value;
        assert!(call("save_collection_settings", bad).is_err());
    }
    let mut zero = args.clone();
    zero["plan"]["post"]["batchSize"] = json!(0);
    assert_business_error(
        call("save_collection_settings", zero).unwrap_err(),
        "短文每次采集人数必须为正整数",
    );
    let mut bad = args;
    bad["settings"]["active"] = json!("Docker");
    assert!(call("save_collection_settings", bad).is_err());
    assert!(call(
        "save_collection_settings",
        json!({"settings":settings,"plan":{"enabled":true,"times":[]}})
    )
    .is_err());
    assert_eq!(call("collection_settings", json!({})).unwrap(), saved);

    let mut both = saved;
    both["plan"]["post"]["collector"] = json!("xbrowser");
    both["plan"]["post"]["batchSize"] = json!(4294967295_u32);
    both["plan"]["youtube"] =
        json!({"enabled":true,"times":["17:00"],"poToken":true,"useGpu":true});
    assert!(call("save_collection_settings", both.clone())
        .unwrap()
        .is_null());
    let mut old_client = both.clone();
    old_client["plan"]
        .as_object_mut()
        .unwrap()
        .remove("youtube");
    assert!(call("save_collection_settings", old_client)
        .unwrap()
        .is_null());
    let mut duplicate = both.clone();
    duplicate["plan"]["youtube"]["times"] = json!(["17:00", "17:00"]);
    assert_eq!(
        call("save_collection_settings", duplicate).unwrap_err()["code"],
        500
    );
    assert_eq!(call("collection_settings", json!({})).unwrap(), both);

    // Older settings omit both options, which default to false.
    let mut without_po_token = both.clone();
    without_po_token["plan"]["youtube"] = json!({"enabled":true,"times":["17:00"]});
    assert!(call("save_collection_settings", without_po_token)
        .unwrap()
        .is_null());
    both["plan"]["youtube"]["poToken"] = json!(false);
    both["plan"]["youtube"]["useGpu"] = json!(false);
    assert_eq!(call("collection_settings", json!({})).unwrap(), both);
    assert_eq!(
        social_service::services::schedule::configuration(dir.path())
            .unwrap()
            .plan
            .post
            .collector,
        social_model::models::schedule::PostCollector::XBrowser
    );

    let err = call(
        "test_browser",
        json!({"settings":{"active":"docker","localUrl":"","dockerUrl":"not a URL"}}),
    )
    .unwrap_err();
    let message = err["message"].as_str().unwrap();
    assert!(!message.contains("invalid args"), "{err}");
    assert_business_error(err.clone(), message);
    assert!(call(
        "test_browser",
        json!({"settings":{"active":"local","local_url":"http://127.0.0.1:1","dockerUrl":""}})
    )
    .is_err());
}
