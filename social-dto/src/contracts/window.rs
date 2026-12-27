use crate::models::window::WindowSettings;
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct WindowSettingsDto {
    pub close_to_tray: bool,
}

impl From<WindowSettings> for WindowSettingsDto {
    fn from(settings: WindowSettings) -> Self {
        Self {
            close_to_tray: settings.close_to_tray,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct UpdateWindowSettingsRequest {
    pub close_to_tray: bool,
}

impl From<UpdateWindowSettingsRequest> for WindowSettings {
    fn from(request: UpdateWindowSettingsRequest) -> Self {
        Self {
            close_to_tray: request.close_to_tray,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json};

    #[test]
    fn window_contract_requires_a_boolean_and_only_exposes_the_preference() {
        for invalid in [
            json!({}),
            json!({"closeToTray":null}),
            json!({"closeToTray":1}),
            json!({"close_to_tray":true}),
        ] {
            assert!(from_value::<UpdateWindowSettingsRequest>(invalid).is_err());
        }
        for value in [false, true] {
            let payload = json!({"closeToTray":value});
            let request: UpdateWindowSettingsRequest = from_value(payload.clone()).unwrap();
            let model: WindowSettings = request.into();
            assert_eq!(model.close_to_tray, value);
            assert_eq!(json!(WindowSettingsDto::from(model)), payload);
        }
    }
}
