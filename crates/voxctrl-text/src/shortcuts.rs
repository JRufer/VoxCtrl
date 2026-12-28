//! Snippets said after "insert": "insert my address" types the address, and
//! "my address" on its own stays as said. The same rules as VoxCtrl Keys'
//! voice shortcuts.

use std::collections::HashMap;

use regex::Regex;

/// A pause heard as a comma may come between the words; the end of a sentence
/// may not.
const GAP: &str = r#"[\s,;:"“”‘\-]+"#;

fn words(name: &str) -> impl Iterator<Item = &str> {
    name.split(|c: char| !c.is_alphanumeric() && !matches!(c, '\'' | '’'))
        .map(|w| w.trim_matches(['\'', '’']))
        .filter(|w| !w.is_empty())
}

/// What makes two names the same when said.
fn key(name: &str) -> String {
    let words: Vec<String> =
        words(name).map(|w| w.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()).collect();
    // Saved with the "insert" it is said after.
    match words.split_first() {
        Some((first, rest)) if first == "insert" && !rest.is_empty() => rest.join(" "),
        _ => words.join(" "),
    }
}

/// `text` with each "insert <name>" replaced by that snippet's text, exactly
/// as it was saved. The longest name wins: "my address at work" before "my
/// address".
pub fn expand_inserted(text: &str, snippets: &HashMap<String, String>) -> String {
    if snippets.is_empty() || !text.to_lowercase().contains("insert") {
        return text.to_string();
    }
    let mut by_key: Vec<(String, &String)> = crate::longest_first(snippets)
        .into_iter()
        .map(|(name, expansion)| (key(name), expansion))
        .filter(|(key, _)| !key.is_empty())
        .collect();
    by_key.sort_by_key(|(key, _)| std::cmp::Reverse(key.chars().count()));
    let names: Vec<String> = by_key
        .iter()
        .map(|(key, _)| {
            // An apostrophe in the name or in the transcript makes no difference.
            let word = |w: &str| w.chars().map(|c| regex::escape(&c.to_string())).collect::<Vec<_>>().join("['’]?");
            key.split(' ').map(word).collect::<Vec<_>>().join(GAP)
        })
        .collect();
    let Ok(said) = Regex::new(&format!(r"(?i)\binsert{GAP}({})\b", names.join("|"))) else {
        return text.to_string();
    };

    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for found in said.captures_iter(text) {
        let whole = found.get(0).unwrap();
        let name = key(&found[1]);
        let Some((_, expansion)) = by_key.iter().find(|(key, _)| *key == name) else { continue };
        out.push_str(&text[copied..whole.start()]);
        out.push_str(expansion);
        copied = whole.end();
        let rest = &text[copied..];
        if text[..whole.start()].trim().is_empty() && !rest.contains(char::is_alphanumeric) {
            // Nothing else was said: no full stop the user did not ask for.
            copied = text.len();
        } else if expansion.ends_with(['.', '!', '?']) && rest.starts_with('.') {
            // "…Kind regards." is not followed by another full stop.
            copied += 1;
        }
    }
    out.push_str(&text[copied..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expand(text: &str) -> String {
        let snippets = [
            ("my address", "12 Hill Rd, Apt $1"),
            ("my address at work", "1 Office Park"),
            ("mum's number", "555 0100"),
            ("sign off", "Kind regards."),
            ("insert greeting", "Hello there"),
        ];
        expand_inserted(text, &snippets.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())
    }

    #[test]
    fn only_after_insert() {
        assert_eq!(expand("Send it to my address."), "Send it to my address.");
        assert_eq!(expand("Send it to insert my address."), "Send it to 12 Hill Rd, Apt $1.");
        assert_eq!(expand("Reinsert my address"), "Reinsert my address");
        assert_eq!(expand("Insert my addresses"), "Insert my addresses");
        assert_eq!(expand("Insert the coin"), "Insert the coin");
    }

    #[test]
    fn said_alone_it_is_exactly_the_saved_text() {
        assert_eq!(expand("Insert my address."), "12 Hill Rd, Apt $1");
        assert_eq!(expand("Insert, my address."), "12 Hill Rd, Apt $1");
    }

    #[test]
    fn the_longest_name_wins() {
        assert_eq!(expand("insert my address at work please"), "1 Office Park please");
    }

    #[test]
    fn punctuation_and_apostrophes_do_not_matter() {
        assert_eq!(expand("call insert mums number now"), "call 555 0100 now");
        assert_eq!(expand("call insert mum’s number now"), "call 555 0100 now");
        assert_eq!(expand("What do I insert? My address."), "What do I insert? My address.");
        assert_eq!(expand("Thanks. Insert sign off."), "Thanks. Kind regards.");
    }

    #[test]
    fn a_name_saved_with_insert_is_said_with_one() {
        assert_eq!(expand("and insert greeting to all"), "and Hello there to all");
    }

    #[test]
    fn several_in_one_dictation() {
        assert_eq!(expand("insert greeting, insert my address, bye"), "Hello there, 12 Hill Rd, Apt $1, bye");
    }
}
