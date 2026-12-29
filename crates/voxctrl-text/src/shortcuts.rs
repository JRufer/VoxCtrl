//! Snippets said after "insert": "insert my address" types the address, and
//! "my address" on its own stays as said. The same rules as VoxCtrl Keys'
//! voice shortcuts.

use std::collections::HashMap;

use regex::Regex;

/// A pause heard as a comma may come between the words; the end of a sentence
/// or of a line may not.
const GAP: &str = r#"(?:[^\S\r\n]|[,;:"“”‘\-])+"#;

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
    expand(text, snippets, str::to_string)
}

/// [`expand_inserted`], and in the rest of `text` a snippet's name is enough.
/// Text that was put in is not searched for names again: "sign off" saved as
/// "Sign off, Jane" would otherwise be expanded twice.
pub fn expand_inserted_and_named(text: &str, snippets: &HashMap<String, String>) -> String {
    expand(text, snippets, |rest| crate::expand_snippets(rest, snippets))
}

fn expand(text: &str, snippets: &HashMap<String, String>, others: impl Fn(&str) -> String) -> String {
    if snippets.is_empty() || !text.to_lowercase().contains("insert") {
        return others(text);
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
        return others(text);
    };

    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for found in said.captures_iter(text) {
        let whole = found.get(0).unwrap();
        let name = key(&found[1]);
        let Some((_, expansion)) = by_key.iter().find(|(key, _)| *key == name) else { continue };
        out.push_str(&others(&text[copied..whole.start()]));
        out.push_str(expansion);
        copied = whole.end();
        let rest = &text[copied..];
        if text[..whole.start()].trim().is_empty() && !rest.contains(char::is_alphanumeric) {
            // Nothing else was said: not the punctuation speech recognition
            // ends a sentence with, but a "new line" that was asked for.
            copied += rest.find(['\r', '\n']).unwrap_or(rest.len());
        } else if expansion.ends_with(['.', '!', '?']) && rest.starts_with('.') {
            // "…Kind regards." is not followed by another full stop.
            copied += 1;
        }
    }
    out.push_str(&others(&text[copied..]));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(snippets: &[(&str, &str)]) -> HashMap<String, String> {
        snippets.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn expand(text: &str) -> String {
        let snippets = [
            ("my address", "12 Hill Rd, Apt $1"),
            ("my address at work", "1 Office Park"),
            ("mum's number", "555 0100"),
            ("sign off", "Kind regards."),
            ("insert greeting", "Hello there"),
        ];
        expand_inserted(text, &saved(&snippets))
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
        // Recognisers end a short phrase with any of these.
        assert_eq!(expand("Insert my address?"), "12 Hill Rd, Apt $1");
        assert_eq!(expand("Insert my address! "), "12 Hill Rd, Apt $1");
    }

    #[test]
    fn a_line_break_that_was_asked_for_stays() {
        assert_eq!(expand("Insert my address. \n"), "12 Hill Rd, Apt $1\n");
        assert_eq!(expand("What to insert\nMy address"), "What to insert\nMy address");
    }

    #[test]
    fn the_name_said_word_for_word_wins() {
        let both = saved(&[("greeting", "Hi"), ("insert greeting", "Hello there")]);
        assert_eq!(expand_inserted("insert greeting", &both), "Hello there");
        assert_eq!(expand_inserted_and_named("a greeting, insert greeting", &both), "a Hi, Hello there");
    }

    #[test]
    fn inserted_text_is_not_expanded_again() {
        let snippets = saved(&[("sign off", "Sign off, Jane"), ("addr", "12 Hill Rd")]);
        assert_eq!(expand_inserted_and_named("insert sign off", &snippets), "Sign off, Jane");
        assert_eq!(
            expand_inserted_and_named("to addr, insert sign off, addr", &snippets),
            "to 12 Hill Rd, Sign off, Jane, 12 Hill Rd"
        );
        assert_eq!(expand_inserted_and_named("to addr", &snippets), "to 12 Hill Rd");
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
