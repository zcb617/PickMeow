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
            "post":{"enabled":false,"interval":1,"unit":"hours"}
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
        "post":{"enabled":true,"interval":15,"unit":"minutes"}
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
        ("unit", json!("days")),
        ("enabled", json!(null)),
    ] {
        let mut bad = args.clone();
        bad["plan"]["post"][key] = value;
        assert!(call("save_collection_settings", bad).is_err());
    }
    let mut bad = args;
    bad["settings"]["active"] = json!("Docker");
    assert!(call("save_collection_settings", bad).is_err());
    assert!(call(
        "save_collection_settings",
        json!({"settings":settings,"plan":{"enabled":true,"times":[]}})
    )
    .is_err());
    assert_eq!(call("collection_settings", json!({})).unwrap(), saved);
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
