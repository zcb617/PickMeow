use crate::models::ImportResult;

pub fn profile_host(host: &str) -> bool {
    matches!(host, "youtube.com" | "www.youtube.com" | "m.youtube.com")
}

pub fn profile(path: &str) -> ImportResult<(String, String)> {
    let handle = path
        .strip_prefix('@')
        .ok_or("请使用 YouTube 的 @账号 频道主页")?;
    let separator = |c| matches!(c, '_' | '-' | '.' | '·');
    if !(1..=30).contains(&handle.chars().count())
        || handle.starts_with(separator)
        || handle.ends_with(separator)
        || !handle.chars().all(|c| c.is_alphanumeric() || separator(c))
    {
        return Err("YouTube 频道账号无效".into());
    }
    Ok((
        handle.to_owned(),
        format!("https://www.youtube.com/@{handle}"),
    ))
}
