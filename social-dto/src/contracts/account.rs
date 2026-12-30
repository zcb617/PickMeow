use super::JsInteger;
use crate::models::account::{Follow, Profile};
use serde::Serialize;

#[derive(Serialize)]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct FollowDto {
    id: JsInteger,
    #[serde(flatten)]
    profile: Profile,
    name: String,
    notes: String,
    enabled: bool,
    #[serde(rename = "youtubeArchiveId", skip_serializing_if = "Option::is_none")]
    youtube_archive_id: Option<String>,
}

impl TryFrom<Follow> for FollowDto {
    type Error = &'static str;

    fn try_from(follow: Follow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: follow.id.try_into()?,
            profile: follow.profile,
            name: follow.name,
            notes: follow.notes,
            enabled: follow.enabled,
            youtube_archive_id: follow.youtube_archive_id,
        })
    }
}
