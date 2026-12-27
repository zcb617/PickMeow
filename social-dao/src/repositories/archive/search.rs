use crate::models::archive::{SearchHit, Snippet, Span};
use pinyin::ToPinyin;
use rusqlite::Connection;
fn highlights(text: &str, terms: &[String], nickname: bool) -> Vec<Span> {
    let lower = text.to_lowercase();
    let mut spans = Vec::new();
    for term in terms {
        for (i, _) in lower.match_indices(term) {
            spans.push((i, i + term.len()));
        }
        if nickname {
            spans.extend(name_match(&lower, term));
        }
    }
    if spans.is_empty() {
        return spans;
    }
    let mut boundaries = vec![0];
    for ch in text.chars() {
        let size = ch.to_lowercase().map(char::len_utf8).sum::<usize>();
        boundaries.push(boundaries.last().unwrap() + size);
    }
    spans.sort_unstable();
    let mut merged: Vec<Span> = Vec::new();
    for (from, to) in spans {
        let start = boundaries.partition_point(|&b| b <= from) - 1;
        let end = boundaries.partition_point(|&b| b < to);
        if let Some(last) = merged.last_mut().filter(|s| s.1 >= start) {
            last.1 = last.1.max(end);
        } else {
            merged.push((start, end));
        }
    }
    merged
}

// Start at a character boundary, never inside a syllable. The last syllable
// may be incomplete (yu + z), and initials can be mixed with full syllables.
fn name_match(name: &str, term: &str) -> Option<Span> {
    if term.len() < 2 || !term.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let mut offsets = vec![(0, 0)];
    for (i, ch) in name.char_indices() {
        let end = i + ch.len_utf8();
        let mut buf = [0; 4];
        let syllable = match ch.to_pinyin() {
            Some(py) => py.plain(),
            None => ch.encode_utf8(&mut buf),
        };
        let mut next = vec![(0, end)];
        for (offset, start) in offsets {
            let rest = &term[offset..];
            if syllable.starts_with(rest) {
                return Some((start, end));
            }
            if rest.starts_with(syllable) {
                next.push((offset + syllable.len(), start));
            }
            if rest.as_bytes()[0] == syllable.as_bytes()[0] {
                next.push((offset + 1, start));
            }
        }
        next.sort_unstable();
        next.dedup();
        offsets = next;
    }
    None
}

// Lowercase byte offsets can differ from the original (e.g. İ).
fn snippet(field: &'static str, text: &str, start: usize, len: usize) -> Snippet {
    let mut offset = 0;
    let mut chars = text.chars();
    let mut before = String::new();
    let mut matched = String::new();
    while offset < start + len {
        let Some(ch) = chars.next() else { break };
        offset += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
        if offset <= start {
            before.push(ch);
        } else {
            matched.push(ch);
        }
    }
    if let Some((i, _)) = before.char_indices().rev().nth(12) {
        before.replace_range(..i, "…");
    }
    let mut after: String = chars.by_ref().take(24).collect();
    if chars.next().is_some() {
        after.push('…');
    }
    Snippet {
        field,
        before,
        matched,
        after,
    }
}

pub fn search(db: &Connection, query: &str) -> rusqlite::Result<Vec<SearchHit>> {
    let terms: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut stmt = db.prepare(
        "SELECT article_id, author_name, author_handle, title, coalesce(excerpt, ''), body FROM articles",
    )?;
    let mut rows = stmt.query([])?;
    let mut hits = Vec::new();
    while let Some(row) = rows.next()? {
        let mut pending = terms.clone();
        let mut rank = usize::MAX;
        let mut preview = None;
        // Consume each term at its strongest match; skip the body when possible.
        for (column, priority, field) in [
            (1, 0, "author"),
            (2, 0, "handle"),
            (3, 1, "title"),
            (4, 2, "excerpt"),
            (5, 3, "body"),
        ] {
            let text = row.get_ref(column)?.as_str()?;
            let lower = text.to_lowercase();
            pending.retain(|term| {
                if let Some(start) = lower.find(term) {
                    if priority >= 2 || field == "handle" {
                        preview = Some((field, text, start, term.len()));
                    }
                } else if field != "author" || name_match(&lower, term).is_none() {
                    return true;
                }
                rank = rank.min(priority);
                false
            });
            if pending.is_empty() {
                hits.push(SearchHit {
                    id: row.get(0)?,
                    rank,
                    author: highlights(row.get_ref(1)?.as_str()?, &terms, true),
                    handle: highlights(row.get_ref(2)?.as_str()?, &terms, false),
                    title: highlights(row.get_ref(3)?.as_str()?, &terms, false),
                    snippet: preview
                        .map(|(field, text, start, len)| snippet(field, text, start, len)),
                });
                break;
            }
        }
    }
    hits.sort_by_key(|hit| hit.rank);
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nickname_syllables() {
        for query in [
            "yu", "yuz", "yuzong", "yz", "yzl", "yzong", "zongl", "yzlai",
        ] {
            assert!(name_match("雨棕林ai", query).is_some(), "{query}");
        }
        assert!(name_match("雨棕林ai", "ong").is_none());
        assert!(name_match("雨棕林ai", "yl").is_none());
        assert_eq!(highlights("雨棕林AI", &["yuz".into()], true), [(0, 2)]);
        assert_eq!(
            highlights("🚀İ AI 和 ai", &["ai".into(), "a".into()], false),
            [(3, 5), (8, 10)]
        );
    }

    #[test]
    fn ranking_and_original_case() -> rusqlite::Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE articles(article_id,author_name,author_handle,title,excerpt,body);
            INSERT INTO articles VALUES ('b','得否','@x','标题',NULL,'İ 🔎 kYuZ0'),
            ('e','','','','yuz','yuz'),('t','','','YUZ',NULL,''),('a','雨棕林AI','@AI_Example','标题',NULL,'');")?;
        let hits = search(&db, "Yuz")?;
        assert_eq!(
            hits.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(),
            ["a", "t", "e", "b"]
        );
        let s = hits[3].snippet.as_ref().unwrap();
        assert_eq!((&*s.before, &*s.matched, &*s.after), ("İ 🔎 k", "YuZ", "0"));
        let hits = search(&db, "yzl 标题")?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].author, [(0, 3)]);
        assert_eq!(hits[0].title, [(0, 2)]);
        db.execute(
            "UPDATE articles SET title='AI 标题' WHERE article_id='a'",
            [],
        )?;
        let hits = search(&db, "ai")?;
        assert_eq!(hits[0].author, [(3, 5)]);
        assert_eq!(hits[0].handle, [(1, 3)]);
        assert_eq!(hits[0].title, [(0, 2)]);
        Ok(())
    }
}
