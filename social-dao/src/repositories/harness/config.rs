use super::{Entry, HarnessKind, Install, Result, SERVER};
use serde_json::{
    json,
    value::{to_raw_value, RawValue},
    Value,
};
use std::collections::BTreeMap;
use toml_edit::{DocumentMut, InlineTable, Item, Table, TableLike};

// Keep unrelated JSON values as original text (including large numbers in ~/.claude.json).
type Object = BTreeMap<String, Box<RawValue>>;
const JSON_ERROR: &str = "JSON 配置损坏或结构异常，已拒绝改写";
const TOML_ERROR: &str = "TOML 配置损坏或结构异常，已拒绝改写";
fn object(parent: &Object, key: &str) -> Result<Object> {
    match parent.get(key) {
        Some(raw) => serde_json::from_str(raw.get()).map_err(|_| JSON_ERROR),
        None => Ok(Object::new()),
    }
}
fn raw(data: &impl serde::Serialize) -> Result<Box<RawValue>> {
    to_raw_value(data).map_err(|_| JSON_ERROR)
}
fn transport(kind: HarnessKind) -> Option<&'static str> {
    match kind {
        HarnessKind::Opencode => Some("remote"),
        HarnessKind::ClaudeCode => Some("http"),
        _ => None,
    }
}

pub(super) enum Config {
    Codex(Box<DocumentMut>),
    Json { root: Object, servers: Object },
}
impl Config {
    pub fn parse(kind: HarnessKind, source: Option<&str>) -> Result<Self> {
        if kind == HarnessKind::Codex {
            let doc = source
                .unwrap_or_default()
                .parse::<DocumentMut>()
                .map_err(|_| TOML_ERROR)?;
            if doc.get("mcp_servers").is_some_and(|m| !m.is_table_like()) {
                return Err(TOML_ERROR);
            }
            return Ok(Self::Codex(Box::new(doc)));
        }
        let root = serde_json::from_str(source.unwrap_or("{}")).map_err(|_| JSON_ERROR)?;
        let servers = if kind == HarnessKind::Opencode {
            object(&object(&root, "mcp")?, "servers")?
        } else {
            object(&root, "mcpServers")?
        };
        Ok(Self::Json { root, servers })
    }
    pub fn entry(&self, kind: HarnessKind) -> Result<Option<Entry>> {
        match self {
            Self::Codex(doc) => {
                let Some(s) = doc.get("mcp_servers").and_then(|m| m.get(SERVER)) else {
                    return Ok(None);
                };
                Ok(Some(Entry {
                    url: s.get("url").and_then(Item::as_str).map(str::to_owned),
                    authorization: s
                        .get("http_headers")
                        .and_then(|v| v.get("Authorization"))
                        .and_then(Item::as_str)
                        .map(str::to_owned),
                    transport_ok: true,
                }))
            }
            Self::Json { servers, .. } => {
                let Some(server) = servers.get(SERVER) else {
                    return Ok(None);
                };
                let v: Value = serde_json::from_str(server.get()).map_err(|_| JSON_ERROR)?;
                let url = v["url"].as_str().or_else(|| {
                    if kind == HarnessKind::Antigravity {
                        v["serverUrl"].as_str()
                    } else {
                        None
                    }
                });
                Ok(Some(Entry {
                    url: url.map(str::to_owned),
                    authorization: v["headers"]["Authorization"].as_str().map(str::to_owned),
                    transport_ok: transport(kind).is_none_or(|t| v["type"] == t),
                }))
            }
        }
    }
    pub fn edit(&mut self, kind: HarnessKind, target: Option<&Install>) -> Result<String> {
        match self {
            Self::Codex(doc) => {
                if !doc.contains_key("mcp_servers") {
                    let mut table = Table::new();
                    table.set_implicit(true);
                    doc["mcp_servers"] = Item::Table(table);
                }
                let servers = doc["mcp_servers"].as_table_like_mut().ok_or(TOML_ERROR)?;
                if let Some(target) = target {
                    if !servers.get(SERVER).is_some_and(Item::is_table_like) {
                        servers.insert(SERVER, Item::Table(Table::new()));
                    }
                    let table = servers
                        .get_mut(SERVER)
                        .and_then(Item::as_table_like_mut)
                        .ok_or(TOML_ERROR)?;
                    set_string(table, "url", target.url);
                    if !table.get("http_headers").is_some_and(Item::is_table_like) {
                        table.insert("http_headers", toml_edit::value(InlineTable::new()));
                    }
                    let headers = table
                        .get_mut("http_headers")
                        .and_then(Item::as_table_like_mut)
                        .ok_or(TOML_ERROR)?;
                    set_string(headers, "Authorization", target.authorization);
                } else {
                    servers.remove(SERVER);
                }
                Ok(doc.to_string())
            }
            Self::Json { root, servers } => {
                if let Some(target) = target {
                    let mut value =
                        json!({"url":target.url,"headers":{"Authorization":target.authorization}});
                    if let Some(t) = transport(kind) {
                        value["type"] = json!(t);
                    }
                    if kind == HarnessKind::Pi {
                        value["description"] = json!("内容工作台：只读检索归档文章和最新互动");
                    }
                    servers.insert(SERVER.into(), raw(&value)?);
                } else {
                    servers.remove(SERVER);
                }
                if kind == HarnessKind::Opencode {
                    let mut mcp = object(root, "mcp")?;
                    mcp.insert("servers".into(), raw(servers)?);
                    root.insert("mcp".into(), raw(&mcp)?);
                } else {
                    root.insert("mcpServers".into(), raw(servers)?);
                }
                Ok(serde_json::to_string_pretty(root).map_err(|_| JSON_ERROR)? + "\n")
            }
        }
    }
}
fn set_string(table: &mut dyn TableLike, key: &str, value: &str) {
    let mut replacement = toml_edit::Value::from(value);
    if let Some(old) = table.get_mut(key).and_then(Item::as_value_mut) {
        *replacement.decor_mut() = old.decor().clone();
        *old = replacement;
    } else {
        table.insert(key, Item::Value(replacement));
    }
}
