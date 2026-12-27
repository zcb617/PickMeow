use serde::{Deserialize, Deserializer, Serialize};
use serde_json::value::RawValue;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum ArticleFormatKind {
    Paragraph,
    Heading1,
    Heading2,
    Heading3,
    Quote,
    Ordered,
    Unordered,
    Code,
    Divider,
    TableHeader,
    TableRow,
}

#[derive(Debug, Deserialize, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(deny_unknown_fields)]
pub struct ArticleFormatSegment {
    pub kind: ArticleFormatKind,
    pub runs: Vec<ArticleFormatRun>,
}

#[derive(Debug, Deserialize, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(deny_unknown_fields)]
pub struct ArticleFormatRun {
    pub text: String,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub strike: bool,
    #[serde(default)]
    pub code: bool,
    pub link: Option<String>,
}

// An invalid optional sidecar must not make the surrounding text or media unreadable.
pub fn deserialize_format<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<ArticleFormatSegment>>, D::Error> {
    let raw = Box::<RawValue>::deserialize(deserializer)?;
    Ok(serde_json::from_str(raw.get()).ok())
}

pub fn validated_format(
    kind: &str,
    text: Option<&str>,
    mut format: Vec<ArticleFormatSegment>,
) -> Option<Vec<ArticleFormatSegment>> {
    if kind != "text" || format.is_empty() {
        return None;
    }
    if format.iter().any(|segment| match segment.kind {
        ArticleFormatKind::Divider => segment.runs.iter().any(|run| !run.text.trim().is_empty()),
        _ => segment.runs.is_empty(),
    }) {
        return None;
    }
    let plain = format
        .iter()
        .flat_map(|segment| &segment.runs)
        .flat_map(|run| run.text.chars());
    if !plain
        .filter(|c| !c.is_whitespace())
        .eq(text?.chars().filter(|c| !c.is_whitespace()))
    {
        return None;
    }
    for run in format.iter_mut().flat_map(|segment| &mut segment.runs) {
        run.link = run.link.as_deref().and_then(safe_link);
    }
    Some(format)
}

fn safe_link(raw: &str) -> Option<String> {
    let (_, rest) = raw.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty()
        || authority.contains('@')
        || raw.contains('\\')
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let url = url::Url::parse(raw).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_format_is_discarded_without_rejecting_the_capture_block() {
        use crate::models::capture::Block;

        for invalid in [
            "1e999",
            r#"[{"kind":"rawHtml","runs":[{"text":"正文"}]}]"#,
            r#"[{"kind":"paragraph","runs":[{"text":"正文","bold":"true"}]}]"#,
        ] {
            let block: Block = serde_json::from_str(&format!(
                r#"{{"type":"text","text":"正文","format":{invalid}}}"#
            ))
            .unwrap();
            assert_eq!(block.text.as_deref(), Some("正文"));
            assert!(block.format.is_none(), "{invalid}");
        }
    }

    #[test]
    fn safe_link_keeps_only_absolute_http_without_credentials() {
        assert_eq!(
            safe_link("https://example.org/a(b)?x=1&y=2").as_deref(),
            Some("https://example.org/a(b)?x=1&y=2")
        );
        assert_eq!(
            safe_link("http://example.org/").as_deref(),
            Some("http://example.org/")
        );
        for raw in [
            "https://name@host.test/",
            "https://name:pass@host.test/",
            "https://@host.test/",
            "https:///host.test/",
            "https://host.test\\@other.test/",
            "https://host.test/\n",
            "//host.test/",
            "javascript:alert(1)",
            "data:text/html,hello",
            "ftp://host.test/",
        ] {
            assert_eq!(safe_link(raw), None, "{raw}");
        }
    }
}
