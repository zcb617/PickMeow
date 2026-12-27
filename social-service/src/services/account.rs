use crate::{
    models::{
        account::{Follow, Platform, Profile},
        archive::{filename, Account, Interruption},
        ImportResult,
    },
    platforms::{browser, x, youtube},
    repositories::account::Accounts,
};
use percent_encoding::percent_decode_str;
use pinyin::ToPinyin;
use std::path::Path;
use url::Url;

fn nickname_syllables(name: &str) -> Vec<String> {
    name.to_lowercase()
        .chars()
        .map(|ch| match ch.to_pinyin() {
            Some(py) => py.plain().to_owned(),
            None => ch.to_string(),
        })
        .collect()
}

pub fn parse_profile(input: &str) -> ImportResult<Profile> {
    let input = input.trim();
    let parsed = Url::parse(input).map_err(|_| "请输入完整的 HTTPS 主页链接")?;
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some()
        || input.contains('\\')
        || input.chars().any(char::is_control)
    {
        return Err("请使用不含凭据或自定义端口的 HTTPS 主页链接".into());
    }
    let path = parsed.path().strip_prefix('/').unwrap_or_default();
    let path = percent_decode_str(path.strip_suffix('/').unwrap_or(path)).decode_utf8()?;
    let (platform, handle, url) = match parsed.host_str() {
        Some(host) if x::profile_host(host) => {
            let url = x::profile(&path)?;
            (Platform::X, path.into_owned(), url)
        }
        Some(host) if youtube::profile_host(host) => {
            let (handle, url) = youtube::profile(&path)?;
            (Platform::Youtube, handle, url)
        }
        _ => return Err("目前仅支持 X 和 YouTube 账号主页".into()),
    };
    Ok(Profile {
        platform,
        handle,
        url,
    })
}

fn supported(platform: Platform) -> bool {
    platform == Platform::X
}

pub fn list(data: &Path) -> ImportResult<Vec<Follow>> {
    Accounts::open(data)?.list()
}

fn validate(name: &str, notes: &str) -> ImportResult<()> {
    if name.is_empty()
        || name.chars().any(char::is_control)
        || name.chars().count() > 80
        || filename(name).is_empty()
    {
        return Err("昵称须为 1–80 个字符，且不能仅包含点或空格".into());
    }
    if notes.chars().count() > 500 {
        return Err("备注不能超过 500 个字符".into());
    }
    Ok(())
}

pub fn follow(data: &Path, url: &str, name: &str, notes: &str) -> ImportResult<i64> {
    let profile = parse_profile(url)?;
    let name = if name.trim().is_empty() {
        &profile.handle
    } else {
        name.trim()
    };
    validate(name, notes.trim())?;
    Accounts::open(data)?.follow(&profile, name, notes.trim(), supported(profile.platform))
}

pub fn edit(data: &Path, id: i64, name: &str, notes: &str) -> ImportResult<()> {
    validate(name.trim(), notes.trim())?;
    Accounts::open(data)?.edit(id, name.trim(), notes.trim())
}

pub fn unfollow(data: &Path, id: i64) -> ImportResult<()> {
    Accounts::open(data)?.set_state(id, false, false)
}

pub fn set_collection_enabled(data: &Path, id: i64, enabled: bool) -> ImportResult<()> {
    let repo = Accounts::open(data)?;
    if !supported(repo.get(id)?.profile.platform) {
        return Err("该平台尚未接入采集".into());
    }
    repo.set_state(id, true, enabled)
}

pub fn open_profile(data: &Path, id: i64) -> ImportResult<()> {
    let saved = Accounts::open(data)?.get(id)?.profile;
    let profile = parse_profile(&saved.url)?;
    if profile.platform != saved.platform || profile.handle != saved.handle {
        return Err("账号与主页不匹配".into());
    }
    browser::open(&profile.url)?;
    Ok(())
}

fn collectable(account: &Follow) -> bool {
    supported(account.profile.platform) && account.enabled
}

pub fn accounts(data: &Path) -> ImportResult<Vec<Account>> {
    Ok(list(data)?
        .into_iter()
        .filter(collectable)
        .map(|a| Account {
            handle: a.profile.handle,
            syllables: nickname_syllables(&a.name),
            name: a.name,
        })
        .collect())
}

pub fn require_collectable(data: &Path, handle: &str) -> ImportResult<Follow> {
    let account = Accounts::open(data)?
        .find(Platform::X, handle)?
        .ok_or(Interruption::Skip("作者不在 X 关注名单中"))?;
    if !collectable(&account) {
        return Err(Interruption::Skip("该作者已暂停采集").into());
    }
    Ok(account)
}

pub(super) fn require_collectable_handles(
    data: &Path,
    handles: &[String],
) -> ImportResult<Vec<String>> {
    if handles.is_empty() {
        return Err("请至少指定一位作者".into());
    }
    handles
        .iter()
        .map(|handle| Ok(require_collectable(data, handle)?.profile.handle))
        .collect()
}

#[cfg(test)]
mod tests;
