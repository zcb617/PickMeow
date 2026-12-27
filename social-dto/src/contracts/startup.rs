use crate::models::startup::{StartupAvailability, StartupSettings, StartupState};
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub enum StartupAvailabilityDto {
    Available,
    NonRelease,
    UnsupportedPlatform,
}

impl From<StartupAvailability> for StartupAvailabilityDto {
    fn from(value: StartupAvailability) -> Self {
        match value {
            StartupAvailability::Available => Self::Available,
            StartupAvailability::NonReleaseRuntime => Self::NonRelease,
            StartupAvailability::UnsupportedPlatform => Self::UnsupportedPlatform,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct StartupStateDto {
    availability: StartupAvailabilityDto,
    auto_start: bool,
    start_minimized: bool,
}

impl From<StartupState> for StartupStateDto {
    fn from(value: StartupState) -> Self {
        Self {
            availability: value.availability.into(),
            auto_start: value.settings.auto_start,
            start_minimized: value.settings.start_minimized,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct UpdateStartupRequest {
    auto_start: bool,
    start_minimized: bool,
}

impl From<UpdateStartupRequest> for StartupSettings {
    fn from(value: UpdateStartupRequest) -> Self {
        Self {
            auto_start: value.auto_start,
            start_minimized: value.start_minimized,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json};

    #[test]
    fn startup_contract_requires_bools_and_only_returns_public_state() {
        for invalid in [
            json!({"autoStart":false}),
            json!({"startMinimized":true}),
            json!({"autoStart":null,"startMinimized":false}),
        ] {
            assert!(from_value::<UpdateStartupRequest>(invalid).is_err());
        }
        let request: UpdateStartupRequest =
            from_value(json!({"autoStart":true,"startMinimized":false})).unwrap();
        let state = StartupStateDto::from(StartupState {
            availability: StartupAvailability::Available,
            settings: request.into(),
        });
        assert_eq!(
            json!(state),
            json!({"availability":"available","autoStart":true,"startMinimized":false})
        );
        assert_eq!(
            json!(StartupAvailabilityDto::from(
                StartupAvailability::NonReleaseRuntime
            )),
            "non_release"
        );
        assert_eq!(
            json!(StartupAvailabilityDto::from(
                StartupAvailability::UnsupportedPlatform
            )),
            "unsupported_platform"
        );
    }
}
