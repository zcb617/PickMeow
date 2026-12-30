use crate::models::archive::Span;
use pinyin::ToPinyin;

pub fn highlights(text: &str, terms: &[String], nickname: bool) -> Vec<Span> {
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

pub fn is_pinyin_term(term: &str) -> bool {
    term.len() >= 2 && term.bytes().all(|b| b.is_ascii_alphabetic())
}

// Start at a character boundary, never inside a syllable. The last syllable
// may be incomplete (yu + z), and initials can be mixed with full syllables.
pub fn name_match(name: &str, term: &str) -> Option<Span> {
    if !is_pinyin_term(term) {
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
