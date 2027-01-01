use super::article_format::{deserialize_format, validated_format, ArticleFormatSegment};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
#[derive(Deserialize, Serialize)]
pub struct Block {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_format",
        skip_serializing_if = "Option::is_none"
    )]
    pub format: Option<Vec<ArticleFormatSegment>>,
    pub url: Option<String>,
    #[serde(skip_deserializing)]
    pub file: Option<String>,
    #[serde(skip_deserializing)]
    pub method: Option<String>,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub missing_reason: Option<String>,
}

fn deserialize_blocks<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Block>, D::Error> {
    let mut blocks = Vec::<Block>::deserialize(deserializer)?;
    for block in &mut blocks {
        block.format = block
            .format
            .take()
            .and_then(|format| validated_format(&block.kind, block.text.as_deref(), format));
    }
    Ok(blocks)
}

#[derive(Deserialize, Serialize)]
pub struct Capture {
    pub url: String,
    pub title: String,
    pub published: String,
    pub body: String,
    pub complete: bool,
    #[serde(deserialize_with = "deserialize_blocks")]
    pub blocks: Vec<Block>,
    pub metrics: Value,
    pub nickname: Option<String>,
    pub links: Vec<String>,
    pub cover: Option<String>,
    pub avatar: Option<String>,
    #[serde(skip_deserializing)]
    pub collected: String,
    #[serde(skip_deserializing)]
    pub missing: Vec<String>,
    #[serde(skip)]
    pub restricted: bool,
    #[serde(skip)]
    pub empty_body: bool,
}
