use crate::{models::api::ApiServiceConfig, repositories::api_config};
use std::path::Path;

pub fn load(data: &Path) -> Result<ApiServiceConfig, String> {
    api_config::load(data).map_err(|_| "无法读取接口服务配置".into())
}
pub fn validate(mut config: ApiServiceConfig) -> Result<ApiServiceConfig, String> {
    config.host = config
        .host
        .trim()
        .parse::<core::net::IpAddr>()
        .map_err(|_| "监听 IP 无效")?
        .to_string();
    if config.port < 1024 {
        return Err("监听端口应在 1024 至 65535 之间".into());
    }
    config.token = config.token.trim().into();
    if config.token.contains(char::is_whitespace)
        || config.token.chars().count() > 256
        || config.enabled && config.token.chars().count() < 16
    {
        return Err("Token 不得包含空白字符，最长 256 位，启用时至少 16 位".into());
    }
    Ok(config)
}
pub fn save(data: &Path, config: ApiServiceConfig) -> Result<ApiServiceConfig, String> {
    let config = validate(config)?;
    api_config::save(data, &config).map_err(|_| "无法保存接口服务配置")?;
    Ok(config)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_validation_and_upsert() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let mut c = load(d).unwrap();
        assert!(!c.enabled);
        assert_eq!(c.port, 18321);
        assert_eq!(c.host, "0.0.0.0");
        c.enabled = true;
        for t in [
            "",
            "short",
            "abcdefghijklmnop q",
            "abcdefghijklmnop\nx",
            &"a".repeat(257),
        ] {
            c.token = t.into();
            assert!(save(d, c.clone()).is_err())
        }
        c.token = " aaaaaaaaaaaaaaaa ".into();
        c.host = "localhost".into();
        assert!(save(d, c.clone()).is_err());
        c.host = " ::1 ".into();
        c.port = 1023;
        assert!(save(d, c.clone()).is_err());
        assert!(!load(d).unwrap().enabled);
        for p in [1024, 65535] {
            c.port = p;
            let saved = save(d, c.clone()).unwrap();
            assert!(saved == load(d).unwrap());
            assert_eq!(saved.token.len(), 16);
            assert_eq!(saved.host, "::1");
        }
    }
}
