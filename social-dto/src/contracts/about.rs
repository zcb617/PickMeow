use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(any(test, feature = "bindings"), derive(specta::Type))]
pub struct AboutInfo {
    pub version: &'static str,
    pub revision: Option<&'static str>,
    pub os: &'static str,
    pub arch: &'static str,
    pub development: bool,
}
