use serde::Serialize;

#[derive(Serialize)]
#[cfg_attr(feature = "bindings", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ArticleVideoPlaybackDto {
    pub playback_id: String,
    pub url: String,
}
