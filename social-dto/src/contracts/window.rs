use crate::models::window::WindowSettings;
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct WindowSettingsDto {
    pub close_to_tray: bool,
    pub float_youtube_playback: bool,
}

impl From<WindowSettings> for WindowSettingsDto {
    fn from(settings: WindowSettings) -> Self {
        Self {
            close_to_tray: settings.close_to_tray,
            float_youtube_playback: settings.float_youtube_playback,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct UpdateWindowSettingsRequest {
    pub close_to_tray: bool,
    pub float_youtube_playback: bool,
}

impl From<UpdateWindowSettingsRequest> for WindowSettings {
    fn from(request: UpdateWindowSettingsRequest) -> Self {
        Self {
            close_to_tray: request.close_to_tray,
            float_youtube_playback: request.float_youtube_playback,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json};

    #[test]
    fn window_contract_requires_both_booleans_and_only_exposes_preferences() {
        for invalid in [
            json!({}),
            json!({"closeToTray":null,"floatYoutubePlayback":true}),
            json!({"closeToTray":1,"floatYoutubePlayback":true}),
            json!({"close_to_tray":true,"floatYoutubePlayback":false}),
            json!({"closeToTray":true}),
            json!({"closeToTray":true,"floatYoutubePlayback":null}),
            json!({"closeToTray":true,"floatYoutubePlayback":"true"}),
        ] {
            assert!(from_value::<UpdateWindowSettingsRequest>(invalid).is_err());
        }
        for tray in [false, true] {
            for float in [false, true] {
                let payload = json!({"closeToTray":tray,"floatYoutubePlayback":float});
                let request: UpdateWindowSettingsRequest = from_value(payload.clone()).unwrap();
                let model: WindowSettings = request.into();
                assert_eq!(model.close_to_tray, tray);
                assert_eq!(model.float_youtube_playback, float);
                assert_eq!(json!(WindowSettingsDto::from(model)), payload);
            }
        }
    }
}
