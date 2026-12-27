use crate::models::browser::Settings;
use social_common::browser;
use std::path::Path;

pub fn validate_endpoint(url: &str) -> Result<(), &'static str> {
    browser::endpoint(url).map(|_| ())
}

pub async fn test(settings: Settings, port_file: Option<&Path>) -> Result<String, &'static str> {
    browser::check(settings, port_file).await
}

pub fn open(url: &str) -> std::io::Result<()> {
    webbrowser::open(url)
}
