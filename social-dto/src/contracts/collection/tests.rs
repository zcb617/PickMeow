use super::*;
use serde_json::json;
#[test]
fn bilibili_collection_contract_defaults_days_and_keeps_typed_parts_and_result() {
    let request: CollectRequest =
        serde_json::from_value(json!({"mode":"bilibiliChannels","accountIds":[1,2]})).unwrap();
    assert!(
        matches!(collection::Request::from(request),collection::Request::BilibiliChannels{account_ids:Some(ids),days:1} if ids==[1,2])
    );
    let request: CollectRequest =
        serde_json::from_value(json!({"mode":"bilibiliPart","bvid":"BV0000000002","part":3}))
            .unwrap();
    assert!(
        matches!(collection::Request::from(request),collection::Request::BilibiliPart{bvid,part:3} if bvid=="BV0000000002")
    );
    for days in [json!(-1), json!(1.5)] {
        assert!(serde_json::from_value::<CollectRequest>(
            json!({"mode":"bilibiliChannels","days":days})
        )
        .is_err());
    }
    let value = serde_json::to_value(
        CollectResult::try_from(collection::ManualResult::Bilibili {
            task_id: 1,
            status: TaskStatus::Success,
            video_id: None,
            existing: Some(false),
        })
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        value,
        json!({"mode":"bilibili","taskId":1,"status":"success","videoId":null,"existing":false})
    );
}
#[test]
fn bilibili_plan_presence_is_distinct_from_missing_old_client_segment() {
    let base = json!({"enabled":false,"times":[],"scope":["Articles"]});
    let old: SaveCollectionPlan = serde_json::from_value(base.clone()).unwrap();
    assert!(!old.includes_bilibili());
    let mut value = base;
    value["bilibili"] = json!({"enabled":false,"times":["09:00"],"useGpu":true});
    value["bilibiliCookieAction"] = json!("clear");
    let new: SaveCollectionPlan = serde_json::from_value(value).unwrap();
    assert!(new.includes_bilibili());
    assert!(matches!(
        new.bilibili_cookie_action,
        Some(CookieAction::Clear)
    ));
    let (plan, youtube) = new.into_plan();
    assert!(!youtube);
    assert!(plan.bilibili.use_gpu);
    assert_eq!(plan.bilibili.times, vec!["09:00"]);
}
