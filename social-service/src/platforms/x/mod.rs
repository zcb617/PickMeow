pub mod article;
pub mod column;
pub(crate) mod replies;
pub(crate) mod short_post;
use crate::models::{archive::Interruption, x::source, ImportResult};

fn check_page(value: &serde_json::Value) -> ImportResult<()> {
    if let Some(error) = value["error"].as_str() {
        if value["blocked"] == true {
            return Err(Interruption::Pause(error.to_owned()).into());
        }
        return Err(error.to_owned().into());
    }
    Ok(())
}

pub fn valid_handle(handle: &str) -> bool {
    !handle.is_empty()
        && handle.len() <= 15
        && handle
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

pub fn profile_host(host: &str) -> bool {
    matches!(
        host,
        "x.com" | "www.x.com" | "twitter.com" | "www.twitter.com"
    )
}

pub fn profile(handle: &str) -> ImportResult<String> {
    if !valid_handle(handle)
        || matches!(
            handle.to_ascii_lowercase().as_str(),
            "home"
                | "explore"
                | "search"
                | "settings"
                | "messages"
                | "notifications"
                | "i"
                | "login"
                | "intent"
                | "compose"
        )
    {
        return Err("请填写有效的 X 账号主页，例如 https://x.com/example".into());
    }
    Ok(format!("https://x.com/{handle}"))
}

pub fn post_url(handle: &str, id: &str) -> String {
    format!("https://x.com/{handle}/status/{id}")
}
pub fn parse_target(input: &str) -> ImportResult<(String, String)> {
    let parsed = url::Url::parse(input.trim()).map_err(|_| "请粘贴 X 原帖链接")?;
    if !parsed.username().is_empty() || parsed.password().is_some() || parsed.port().is_some() {
        return Err("请使用不含凭据或端口的 X 原帖地址".into());
    }
    let (id, author) = source(parsed.as_str())?;
    let handle = author[1..].to_owned();
    if handle.len() > 15 || id.len() > 20 || id.starts_with('0') {
        return Err("账号或帖子 ID 无效".into());
    }
    Ok((id, handle))
}
pub fn original_url(url: &str, id: &str) -> ImportResult<String> {
    let (source_id, handle) = source(url)?;
    if source_id != id {
        return Err("原帖地址与文章 ID 不一致".into());
    }
    Ok(post_url(&handle[1..], id))
}
