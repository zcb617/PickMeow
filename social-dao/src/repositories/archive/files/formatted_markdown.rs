use super::literal;
use crate::models::article_format::{
    ArticleFormatKind::{
        Code, Divider, Heading1, Heading2, Heading3, Ordered, Paragraph, Quote, TableHeader,
        TableRow, Unordered,
    },
    ArticleFormatRun, ArticleFormatSegment,
};

fn backticks(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}

fn inline_run(run: &ArticleFormatRun, text: &str, cell: bool) -> String {
    if text.trim().is_empty() {
        return text.to_owned();
    }
    let (before, text, after) = if run.code {
        ("", text, "")
    } else {
        let (before, rest) = text.split_at(text.len() - text.trim_start().len());
        let (text, after) = rest.split_at(rest.trim_end().len());
        (before, text, after)
    };
    // A backslash directly before a cell separator can end the cell in some Markdown renderers.
    let mut contents = if run.code && !(cell && text.contains("\\|")) {
        let fence = "`".repeat(backticks(text) + 1);
        let text = if cell {
            text.replace('|', "\\|")
        } else {
            text.to_owned()
        };
        format!("{fence} {text} {fence}")
    } else {
        // A literal exclamation right before another run's link must not turn it into an image.
        literal(text).replace('!', "\\!")
    };
    let emphasis = match (run.bold, run.italic) {
        (true, true) => "***",
        (true, false) => "**",
        (false, true) => "*",
        (false, false) => "",
    };
    if run.strike {
        contents = format!("~~{contents}~~");
    }
    contents = format!("{emphasis}{contents}{emphasis}");
    if let Some(url) = &run.link {
        let url = url
            .replace('&', "&amp;")
            .replace('<', "%3C")
            .replace('>', "%3E")
            .replace('|', "%7C");
        contents = format!("[{contents}](<{url}>)");
    }
    format!("{before}{contents}{after}")
}

fn inline(runs: &[ArticleFormatRun]) -> String {
    let mut text = String::new();
    for run in runs {
        let next = run
            .text
            .replace("\r\n", "\n")
            .split(['\r', '\n'])
            .map(|line| inline_run(run, line, false))
            .collect::<Vec<_>>()
            .join("\n");
        // Prevent adjacent inline-code delimiters from merging into one longer fence.
        if text.ends_with('`') && next.starts_with('`') {
            text.push(' ');
        }
        text.push_str(&next);
    }
    text.split('\n')
        .map(escape_marker)
        .collect::<Vec<_>>()
        .join("  \n")
}

// The format kind, not punctuation on a continuation line, picks the block type.
fn escape_marker(line: &str) -> String {
    let mut text = line.to_owned();
    let start = text.len() - text.trim_start().len();
    let digits = text[start..].bytes().take_while(u8::is_ascii_digit).count();
    if text[start..].starts_with(['-', '+'])
        || (digits != 0 && text[start + digits..].starts_with(['.', ')']))
    {
        text.insert(start + digits, '\\');
    }
    text
}

fn table_row(row: &ArticleFormatSegment, width: usize) -> String {
    row.runs
        .iter()
        .map(|run| inline_run(run, &run.text.replace(['\r', '\n'], " "), true))
        .chain(std::iter::repeat_with(String::new))
        .take(width)
        .fold("|".into(), |mut line, cell| {
            line.push_str(&format!(" {cell} |"));
            line
        })
}

pub(super) fn render(mut format: &[ArticleFormatSegment]) -> Vec<String> {
    let mut blocks = Vec::new();
    while let Some((segment, rest)) = format.split_first() {
        format = rest;
        let block = match segment.kind {
            Paragraph => inline(&segment.runs),
            Heading1 => format!("# {}", inline(&segment.runs)),
            Heading2 => format!("## {}", inline(&segment.runs)),
            Heading3 => format!("### {}", inline(&segment.runs)),
            Quote => format!("> {}", inline(&segment.runs).replace('\n', "\n> ")),
            Ordered | Unordered => {
                let count = rest.iter().take_while(|s| s.kind == segment.kind).count();
                format = &rest[count..];
                std::iter::once(segment)
                    .chain(&rest[..count])
                    .map(|s| {
                        let (marker, continuation) = if s.kind == Ordered {
                            ("1.", "\n   ")
                        } else {
                            ("-", "\n  ")
                        };
                        format!("{marker} {}", inline(&s.runs).replace('\n', continuation))
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            Code => {
                let text: String = segment.runs.iter().map(|run| run.text.as_str()).collect();
                let fence = "`".repeat((backticks(&text) + 1).max(3));
                let newline = if text.ends_with(['\r', '\n']) {
                    ""
                } else {
                    "\n"
                };
                format!("{fence}\n{text}{newline}{fence}")
            }
            Divider => "---".into(),
            TableHeader | TableRow => {
                let count = rest.iter().take_while(|s| s.kind == TableRow).count();
                let rows = &rest[..count];
                format = &rest[count..];
                let width = rows
                    .iter()
                    .map(|row| row.runs.len())
                    .fold(segment.runs.len(), usize::max);
                let header = if segment.kind == TableHeader {
                    table_row(segment, width)
                } else {
                    // Markdown needs a header line even for a source table with only data cells.
                    format!("|{}", "   |".repeat(width))
                };
                let mut table = vec![header, format!("|{}", " --- |".repeat(width))];
                if segment.kind == TableRow {
                    table.push(table_row(segment, width));
                }
                table.extend(rows.iter().map(|row| table_row(row, width)));
                table.join("\n")
            }
        };
        blocks.push(block);
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hard_breaks_stay_inside_paragraphs_quotes_and_lists() {
        let lines: Vec<ArticleFormatSegment> = serde_json::from_value(json!([
            {"kind":"paragraph","runs":[{"text":"甲"},{"text":"\n"},{"text":"- 乙"}]},
            {"kind":"quote","runs":[{"text":"a\r\nb","bold":true}]},
            {"kind":"ordered","runs":[{"text":"one\ntwo"}]},
            {"kind":"unordered","runs":[{"text":"三\n四"}]}
        ]))
        .unwrap();
        assert_eq!(
            render(&lines),
            [
                "甲  \n\\- 乙",
                "> **a**  \n> **b**",
                "1. one  \n   two",
                "- 三  \n  四"
            ]
        );
    }
}
