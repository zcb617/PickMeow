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
use std::{collections::HashSet, path::Path};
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
    follow_with_youtube(data, url, name, notes, None)
}

pub fn follow_with_youtube(
    data: &Path,
    url: &str,
    name: &str,
    notes: &str,
    youtube_enabled: Option<bool>,
) -> ImportResult<i64> {
    let profile = parse_profile(url)?;
    let name = if name.trim().is_empty() {
        &profile.handle
    } else {
        name.trim()
    };
    validate(name, notes.trim())?;
    let enabled = match profile.platform {
        Platform::X => true,
        Platform::Youtube => youtube_enabled.unwrap_or(false),
    };
    Accounts::open(data)?
        .follow(&profile, name, notes.trim(), enabled)?
        .ok_or_else(|| match profile.platform {
            Platform::X => "已关注该平台账号，请直接编辑".into(),
            Platform::Youtube => "已关注该频道，请直接编辑。".into(),
        })
}

pub async fn refresh_youtube_profile(data: &Path, id: i64) -> ImportResult<()> {
    let account = Accounts::open(data)?.get(id)?;
    if !youtube_channel(&account) {
        return Err("只能刷新已关注的 YouTube 频道".into());
    }
    let (_, url) = youtube::profile(&format!("@{}", account.profile.handle))?;
    let (channel_id, name, avatar) =
        youtube::channel_profile(&url, super::browser::youtube_configuration(data)?.1).await?;
    validate(&name, "")?;
    Accounts::open(data)?.save_youtube_profile(id, &channel_id, &name, avatar.as_deref())
}

pub fn youtube_avatars(data: &Path) -> ImportResult<std::collections::BTreeMap<String, String>> {
    Accounts::open(data)?.youtube_avatars()
}

pub fn edit(data: &Path, id: i64, name: &str, notes: &str) -> ImportResult<()> {
    validate(name.trim(), notes.trim())?;
    Accounts::open(data)?.edit(id, name.trim(), notes.trim())
}

pub fn unfollow(data: &Path, id: i64) -> ImportResult<()> {
    Accounts::open(data)?.set_state(id, false, false)
}

pub fn set_collection_enabled(data: &Path, id: i64, enabled: bool) -> ImportResult<()> {
    Accounts::open(data)?.set_state(id, true, enabled)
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
    account.profile.platform == Platform::X && account.enabled
}

pub(super) fn collectable_accounts(data: &Path) -> ImportResult<impl Iterator<Item = Follow>> {
    Ok(list(data)?.into_iter().filter(collectable))
}

pub fn accounts(data: &Path) -> ImportResult<Vec<Account>> {
    Ok(collectable_accounts(data)?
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

fn youtube_channel(account: &Follow) -> bool {
    account.profile.platform == Platform::Youtube
}

pub(super) fn all_youtube_channels(data: &Path) -> ImportResult<Vec<Follow>> {
    Ok(list(data)?.into_iter().filter(youtube_channel).collect())
}

pub(super) fn youtube_channels(data: &Path, ids: Option<&[i64]>) -> ImportResult<Vec<Follow>> {
    let channels = match ids {
        None => all_youtube_channels(data)?,
        Some(ids) => {
            let repo = Accounts::open(data)?;
            let mut seen = HashSet::new();
            ids.iter()
                .filter(|&&id| seen.insert(id))
                .map(|&id| {
                    let channel = repo.get(id)?;
                    if !youtube_channel(&channel) {
                        return Err("只能选择已关注的 YouTube 频道".into());
                    }
                    Ok(channel)
                })
                .collect::<ImportResult<Vec<_>>>()?
        }
    };
    if channels.is_empty() {
        return Err("请至少选择一个已关注的 YouTube 频道".into());
    }
    Ok(channels)
}

pub(super) fn youtube_channel_active(
    data: &Path,
    channel: &Follow,
    scheduled: bool,
) -> ImportResult<bool> {
    Ok(Accounts::open(data)?
        .find(Platform::Youtube, &channel.profile.handle)?
        .is_some_and(|current| current.id == channel.id && (!scheduled || current.enabled)))
}

pub(super) fn scheduled_youtube_channels(data: &Path, slot_ms: i64) -> ImportResult<Vec<Follow>> {
    Accounts::open(data)?.youtube_scheduled(slot_ms)
}

pub(super) fn youtube_channel_id(data: &Path, id: i64) -> ImportResult<Option<String>> {
    Accounts::open(data)?.youtube_channel_id(id)
}

pub(super) fn youtube_archive_id(data: &Path, id: i64) -> ImportResult<Option<String>> {
    let followed = Accounts::open(data)?.get(id)?;
    if !youtube_channel(&followed) {
        return Err("只能选择已关注的 YouTube 频道".into());
    }
    Ok(followed.youtube_archive_id)
}

pub(super) fn bind_youtube_channel(data: &Path, id: i64, channel_id: &str) -> ImportResult<()> {
    Accounts::open(data)?.bind_youtube_channel(id, channel_id)
}

#[cfg(test)]
mod tests;
