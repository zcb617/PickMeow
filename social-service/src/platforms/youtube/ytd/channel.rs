use super::super::valid_channel_id;
use super::cli::{Cli, Operation};
use crate::models::ImportResult;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use std::time::Duration;
use url::Url;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Channel {
    channel_id: String,
    channel_name: String,
    avatar_url: Option<String>,
}

async fn download_avatar(input: &str) -> ImportResult<String> {
    let url = Url::parse(input)?;
    if url.scheme() != "https"
        || !matches!(
            url.host_str(),
            Some("yt3.googleusercontent.com" | "yt3.ggpht.com")
        )
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("频道头像地址无效".into());
    }
    let bytes = social_common::http::BoundedClient::new(Duration::from_secs(20))?
        .get(url.as_str(), 2 * 1024 * 1024)
        .await?;
    let mime = infer::get(&bytes)
        .map(|kind| kind.mime_type())
        .filter(|mime| {
            matches!(
                *mime,
                "image/jpeg" | "image/png" | "image/webp" | "image/gif"
            )
        })
        .ok_or("频道头像格式无效")?;
    Ok(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

pub(crate) async fn channel_profile(
    url: &str,
    cookies: Option<std::path::PathBuf>,
) -> ImportResult<(String, String, Option<String>)> {
    let channel: Channel = tokio::time::timeout(
        Duration::from_secs(60),
        Cli::with_policy(super::YtdPolicy {
            cookies,
            ..Default::default()
        })
        .invoke(Operation::Channel(url)),
    )
    .await
    .map_err(|_| "获取频道资料超时")?
    .map_err(|e| match e {
        super::YoutubeError::DependencyUnavailable => {
            "请检查 ytd 是否已安装并完成初始化".to_owned()
        }
        super::YoutubeError::InvalidResponse => {
            "返回数据无效，请确认 ytd 支持 channel 命令".to_owned()
        }
        _ => e.to_string(),
    })?;
    if !valid_channel_id(&channel.channel_id) || channel.channel_name.trim().is_empty() {
        return Err("ytd 返回的频道编号或名称无效".into());
    }
    let avatar = match channel.avatar_url {
        Some(url) => Some(
            download_avatar(&url)
                .await
                .map_err(|_| "下载频道头像失败，请稍后刷新")?,
        ),
        None => None,
    };
    Ok((
        channel.channel_id,
        channel.channel_name.trim().to_owned(),
        avatar,
    ))
}
