use crate::models::browser::{Browser, Settings};
use social_common::browser;
use std::path::Path;

pub(crate) fn collection_key(settings: &Settings) -> Result<String, &'static str> {
    browser::endpoint(match settings.active {
        Browser::Local => &settings.local_url,
        Browser::Docker => &settings.docker_url,
    })
    .map(|addr| addr.to_string())
}

pub fn validate_endpoint(url: &str) -> Result<(), &'static str> {
    browser::endpoint(url).map(|_| ())
}

pub async fn test(settings: Settings, port_file: Option<&Path>) -> Result<String, &'static str> {
    browser::check(settings, port_file).await
}

pub fn open(url: &str) -> std::io::Result<()> {
    webbrowser::open(url)
}
