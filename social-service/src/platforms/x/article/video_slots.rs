//! Article detail GraphQL links Draft.js blocks to media independently of player state.
use super::video::valid_url;
use serde_json::Value;
use std::collections::HashMap;
use url::Url;

pub(super) fn matches(src: &str, post_id: &str) -> bool {
    if !src.starts_with("https://x.com/i/api/graphql/") {
        return false;
    }
    Url::parse(src)
        .ok()
        .and_then(|url| {
            let (_, vars) = url.query_pairs().find(|(key, _)| key == "variables")?;
            let vars: Value = serde_json::from_str(&vars).ok()?;
            Some(
                ["focalTweetId", "tweetId"]
                    .iter()
                    .any(|key| vars[*key].as_str() == Some(post_id)),
            )
        })
        .unwrap_or(false)
}

#[derive(PartialEq, Eq, Debug)]
pub(super) struct Slot {
    pub key: String,
    pub urls: Vec<String>,
}

fn target<'a>(v: &'a Value, post_id: &str) -> Option<&'a Value> {
    if v["rest_id"].as_str() == Some(post_id) {
        if let Some(article) = v
            .pointer("/article/article_results/result")
            .filter(|v| v.is_object())
        {
            return Some(article);
        }
    }
    match v {
        Value::Object(map) => map.values().find_map(|v| target(v, post_id)),
        Value::Array(xs) => xs.iter().find_map(|v| target(v, post_id)),
        _ => None,
    }
}

fn key(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::to_owned)
        .or_else(|| v.as_u64().map(|n| n.to_string()))
}

fn best_variant(info: &Value) -> Option<String> {
    info["variants"]
        .as_array()?
        .iter()
        .filter_map(|variant| {
            let mime = variant["content_type"].as_str()?;
            let url = valid_url(variant["url"].as_str()?)?;
            let path = url.path().to_ascii_lowercase();
            if !((mime == "video/mp4" && path.ends_with(".mp4"))
                || (mime == "video/webm" && path.ends_with(".webm")))
            {
                return None;
            }
            Some((variant["bit_rate"].as_u64().unwrap_or_default(), url))
        })
        .max_by_key(|(rate, _)| *rate)
        .map(|(_, url)| url.into())
}

pub(super) fn is_article_detail_response(src: &str) -> bool {
    Url::parse(src).ok().is_some_and(|url| {
        url.path().ends_with("/TweetResultByRestId") || url.path().ends_with("/TweetDetail")
    })
}

pub(super) fn content_state_empty(response: &Value, post_id: &str) -> Option<bool> {
    let article = target(&response["data"], post_id)?;
    let content = article.get("content_state")?;
    let blocks = content.get("blocks")?.as_array()?;
    let entities = content
        .get("entityMap")
        .or_else(|| content.get("entity_map"))?
        .as_array()?;
    Some(blocks.is_empty() && entities.is_empty())
}

pub(super) fn slots(response: &Value, post_id: &str) -> Option<Vec<Slot>> {
    let article = target(&response["data"], post_id)?;
    let content = &article["content_state"];
    let entities: HashMap<_, _> = content
        .get("entityMap")
        .or_else(|| content.get("entity_map"))?
        .as_array()?
        .iter()
        .filter(|e| e["value"]["type"] == "MEDIA")
        .filter_map(|e| {
            Some((
                key(&e["key"])?,
                e.pointer("/value/data/mediaItems")?.as_array()?,
            ))
        })
        .collect();
    let videos: HashMap<_, _> = article["media_entities"]
        .as_array()?
        .iter()
        .filter(|item| item["media_info"]["__typename"] == "ApiVideo")
        .filter_map(|item| {
            Some((
                key(&item["media_id"])?,
                best_variant(&item["media_info"]).unwrap_or_default(),
            ))
        })
        .collect();
    let mut slots = Vec::new();
    for block in content["blocks"].as_array()? {
        if block["type"] != "atomic" {
            continue;
        }
        let Some(block_key) = block["key"].as_str() else {
            continue;
        };
        let Some(ranges) = block
            .get("entityRanges")
            .or_else(|| block.get("entity_ranges"))
            .and_then(Value::as_array)
        else {
            continue;
        };
        let mut urls = Vec::new();
        for range in ranges {
            let Some(items) = key(&range["key"]).and_then(|key| entities.get(&key)) else {
                continue;
            };
            for item in items.iter() {
                if let Some(url) = key(&item["mediaId"]).and_then(|id| videos.get(&id)) {
                    urls.push(url.clone());
                }
            }
        }
        if !urls.is_empty() {
            slots.push(Slot {
                key: block_key.into(),
                urls,
            });
        }
    }
    Some(slots)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn content_state_empty_requires_explicit_empty_arrays_for_target_post() {
        assert!(is_article_detail_response(
            "https://x.com/i/api/graphql/abc/TweetResultByRestId?variables=%7B%22tweetId%22%3A%22123%22%7D"
        ));
        assert!(is_article_detail_response(
            "https://x.com/i/api/graphql/abc/TweetDetail?variables=%7B%22focalTweetId%22%3A%22123%22%7D"
        ));
        assert!(!is_article_detail_response(
            "https://x.com/i/api/graphql/abc/UserArticlesTweets?variables=%7B%22tweetId%22%3A%22123%22%7D"
        ));

        let empty = json!({
            "data": {
                "tweetResult": {
                    "result": {
                        "rest_id": "123",
                        "article": {
                            "article_results": {
                                "result": {
                                    "content_state": { "blocks": [], "entityMap": [] }
                                }
                            }
                        }
                    }
                }
            }
        });
        assert_eq!(content_state_empty(&empty, "123"), Some(true));
        assert_eq!(content_state_empty(&empty, "999"), None);

        let non_empty_blocks = json!({
            "data": {
                "tweetResult": {
                    "result": {
                        "rest_id": "123",
                        "article": {
                            "article_results": {
                                "result": {
                                    "content_state": { "blocks": [{"key":"a"}], "entityMap": [] }
                                }
                            }
                        }
                    }
                }
            }
        });
        assert_eq!(content_state_empty(&non_empty_blocks, "123"), Some(false));

        let non_empty_entities = json!({
            "data": {
                "tweetResult": {
                    "result": {
                        "rest_id": "123",
                        "article": {
                            "article_results": {
                                "result": {
                                    "content_state": { "blocks": [], "entity_map": [{"key":"0"}] }
                                }
                            }
                        }
                    }
                }
            }
        });
        assert_eq!(content_state_empty(&non_empty_entities, "123"), Some(false));

        for incomplete in [
            json!({"data":{"tweetResult":{"result":{"rest_id":"123","article":{"article_results":{"result":{}}}}}}}),
            json!({"data":{"tweetResult":{"result":{"rest_id":"123","article":{"article_results":{"result":{"content_state":{"blocks":[]}}}}}}}}),
            json!({"data":{"tweetResult":{"result":{"rest_id":"123","article":{"article_results":{"result":{"content_state":{"blocks":[],"entityMap":{}}}}}}}}}),
        ] {
            assert_eq!(content_state_empty(&incomplete, "123"), None);
        }
    }
}
