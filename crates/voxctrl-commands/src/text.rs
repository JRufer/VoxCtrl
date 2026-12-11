//! Small text helpers the parsers share.

/// Levenshtein (edit) distance between two strings, over `char`s.
pub fn levenshtein_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() {
        return b.len();
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Lowercase `s` without changing any character's byte length, so byte offsets
/// found in the result are valid in `s` too. The few characters whose lowercase
/// form is longer or shorter in UTF-8 (e.g. `İ`, `ẞ`) are left as they are,
/// which only costs them case-insensitive matching.
pub fn fold_case(s: &str) -> String {
    s.chars()
        .map(|c| {
            let mut lower = c.to_lowercase();
            match (lower.next(), lower.next()) {
                (Some(l), None) if l.len_utf8() == c.len_utf8() => l,
                _ => c,
            }
        })
        .collect()
}

/// The whitespace-separated words of `text` with each one's byte offset into
/// it, so a match on a word that is not the first can still be turned back
/// into a position in the original string.
pub(crate) fn words_with_offsets(text: &str) -> Vec<(usize, &str)> {
    let base = text.as_ptr() as usize;
    text.split_whitespace().map(|w| (w.as_ptr() as usize - base, w)).collect()
}

/// `word` without the punctuation around it.
pub(crate) fn bare(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric()).to_string()
}

/// The folded, bare words of `text`, empty ones dropped.
pub(crate) fn bare_words(text: &str) -> Vec<String> {
    fold_case(text).split_whitespace().map(bare).filter(|w| !w.is_empty()).collect()
}

/// True when the character at a match's edge ends a word.
pub(crate) fn is_boundary(c: Option<char>) -> bool {
    c.is_none_or(|c| c.is_whitespace() || c.is_ascii_punctuation())
}

fn is_opening_punctuation(c: char) -> bool {
    c.is_whitespace() || matches!(c, ':' | ',' | '.' | ';' | '-' | '!' | '?' | '"' | '\'')
}

/// What follows a command word, without the punctuation that joined them.
pub(crate) fn trim_opening(text: &str) -> &str {
    text.trim().trim_start_matches(is_opening_punctuation).trim()
}

/// The message after a target or the agent's name: without the punctuation
/// that joined them and a connector such as "saying" or "that says".
pub(crate) fn clean_payload(post: &str) -> String {
    let text = trim_opening(post);
    let lower = text.to_lowercase();
    for connector in ["saying that", "saying", "that says", "that", "with text", "with content", "with"] {
        if lower.starts_with(connector) && is_boundary(lower[connector.len()..].chars().next()) {
            let after = trim_opening(&text[connector.len()..]);
            if !after.is_empty() {
                return after.to_string();
            }
        }
    }
    text.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_counts_characters() {
        assert_eq!(levenshtein_distance("hermes", "hermès"), 1);
        assert_eq!(levenshtein_distance("", "abc"), 3);
        assert_eq!(levenshtein_distance("vox control", "box control"), 1);
    }

    #[test]
    fn payloads_lose_their_joining_words() {
        assert_eq!(clean_payload(": saying that hello"), "hello");
        assert_eq!(clean_payload(", buy milk"), "buy milk");
        // A connector only counts as a whole word.
        assert_eq!(clean_payload("thats fine"), "thats fine");
    }
}
