use super::ImportResult;
pub fn source(url: &str) -> ImportResult<(String, String)> {
    let url = url::Url::parse(url.trim())?;
    if url.scheme() != "https"
        || !matches!(url.host_str(), Some("x.com" | "www.x.com" | "twitter.com"))
    {
        return Err("不是 X 原帖地址".into());
    }
    let parts: Vec<_> = url.path().trim_matches('/').split('/').collect();
    let [author, "status", id] = &parts[..] else {
        return Err("缺少 /status/ 帖子 ID".into());
    };
    if author.is_empty()
        || !author
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || id.is_empty()
        || !id.bytes().all(|b| b.is_ascii_digit())
    {
        return Err("账号或帖子 ID 无效".into());
    }
    Ok((id.to_string(), format!("@{author}")))
}
