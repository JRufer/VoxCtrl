//! Names and jargon: words close to one of the user's are spelled the way the
//! user spells them. The same rules as VoxCtrl Keys' `NameFixer`.

use std::collections::HashSet;
use std::sync::OnceLock;

use regex::Regex;

use crate::distance_within;

struct Token {
    start: usize,
    end: usize,
    /// Lower case, letters and digits only.
    key: String,
    /// `key` without its last letter, when the word ends in 's.
    bare: Option<String>,
}

struct Name<'a> {
    written: &'a str,
    keys: Vec<String>,
    joined: String,
    /// Written with letters and digits only, so its key is the whole of it:
    /// true of "Cursor", not of "C++".
    plain: bool,
}

struct Match<'a> {
    name: &'a Name<'a>,
    /// How many words of the text it stands for.
    count: usize,
    /// The last of them ends in 's, which stays.
    possessive: bool,
}

fn is_common(word: &str) -> bool {
    static WORDS: OnceLock<HashSet<&'static str>> = OnceLock::new();
    WORDS.get_or_init(|| include_str!("../data/common_words_en.txt").lines().collect()).contains(word)
}

fn key(word: &str) -> String {
    word.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

fn tokens(text: &str) -> Vec<Token> {
    static WORD: OnceLock<Regex> = OnceLock::new();
    let word = WORD.get_or_init(|| Regex::new(r"[\p{L}\p{N}]+(?:['’][\p{L}\p{N}]+)*").unwrap());
    word.find_iter(text)
        .map(|m| {
            let lower = m.as_str().to_lowercase();
            let bare = lower.strip_suffix("'s").or_else(|| lower.strip_suffix("’s")).map(key);
            Token { start: m.start(), end: m.end(), key: key(&lower), bare }
        })
        .collect()
}

/// Spell the names and jargon in `custom_vocab` as the user wrote them,
/// wherever `text` has them or something close: another case, split into
/// other words ("tail scale" for Tailscale), or a slip or two in a word (none
/// in words of up to 3 letters, one in 4, two in longer ones).
///
/// An ordinary English word is never taken for a misheard name, so "reason"
/// is safe from "Jason". In a text that is mostly unknown words, probably
/// another language, only the same letters match.
pub fn correct_custom_vocabulary(text: &str, custom_vocab: &[String]) -> String {
    let mut names: Vec<Name> = custom_vocab
        .iter()
        .map(|written| {
            let written = written.trim();
            let keys: Vec<String> = tokens(written).into_iter().map(|t| t.key).collect();
            let joined = keys.concat();
            Name { written, plain: joined == written.to_lowercase(), keys, joined }
        })
        .filter(|name| !name.joined.is_empty())
        .collect();
    let words = tokens(text);
    if names.is_empty() || words.is_empty() {
        return text.to_string();
    }
    names.sort_by_key(|name| std::cmp::Reverse(name.joined.chars().count()));
    let ordinary = words.iter().filter(|w| is_common(&w.key)).count();
    let guess = words.len() - ordinary <= ordinary + 1;

    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut at = 0;
    while at < words.len() {
        let found = names
            .iter()
            .find_map(|name| same(text, &words[at..], name))
            .or_else(|| guess.then(|| closest(text, &words[at..], &names)).flatten());
        let Some(Match { name, count, possessive }) = found else {
            at += 1;
            continue;
        };
        let last = &words[at + count - 1];
        out.push_str(&text[copied..words[at].start]);
        out.push_str(name.written);
        copied = last.end;
        if possessive {
            let from = text[..last.end].rfind(['\'', '’']).unwrap_or(last.end);
            out.push_str(&text[from..last.end]);
        } else {
            // "Smith Co." written over a full stop that is already there.
            let ending = &name.written[name.written.trim_end_matches(|c: char| !c.is_alphanumeric()).len()..];
            if text[copied..].starts_with(ending) {
                copied += ending.len();
            }
        }
        at += count;
    }
    out.push_str(&text[copied..]);
    out
}

/// Only spaces or a hyphen, on one line, between the first `count` of `words`.
fn together(text: &str, words: &[Token], count: usize) -> bool {
    count <= words.len()
        && words[..count].windows(2).all(|pair| {
            text[pair[0].end..pair[1].start]
                .chars()
                .all(|c| (c.is_whitespace() && !matches!(c, '\n' | '\r')) || c == '-')
        })
}

/// The same letters as `name`, however they are split into words.
fn same<'a>(text: &str, words: &[Token], name: &'a Name<'a>) -> Option<Match<'a>> {
    let mut rest = name.joined.as_str();
    for (i, word) in words.iter().enumerate() {
        let count = i + 1;
        if !together(text, words, count) {
            return None;
        }
        let whole = rest == word.key;
        if whole || word.bare.as_deref() == Some(rest) {
            // "C++" is not every "c" in the text, nor ".NET" every "net".
            let another_word = count == 1 && !name.plain && (name.joined.len() == 1 || is_common(&name.joined));
            return (!another_word).then_some(Match { name, count, possessive: !whole });
        }
        rest = rest.strip_prefix(word.key.as_str())?;
    }
    None
}

/// The name whose every word is within a slip or two of the first of `words`.
fn closest<'a>(text: &str, words: &[Token], names: &'a [Name<'a>]) -> Option<Match<'a>> {
    let mut best: Option<Match> = None;
    let mut fewest = usize::MAX;
    for name in names {
        let count = name.keys.len();
        if !together(text, words, count) {
            continue;
        }
        let bare = words[count - 1].bare.as_deref();
        let mut said: Vec<&str> = words[..count].iter().map(|w| w.key.as_str()).collect();
        if let Some(bare) = bare {
            said[count - 1] = bare;
        }
        let pairs = || said.iter().copied().zip(name.keys.iter().map(String::as_str));
        // A rare word of the name heard right vouches for the others.
        let vouched = pairs().any(|(said, wanted)| said == wanted && !is_common(said));
        let slips = pairs().try_fold(0, |slips, (said, wanted)| {
            if said == wanted {
                return Some(slips);
            }
            if !vouched && is_common(said) {
                return None;
            }
            let allowed = match wanted.chars().count() {
                0..=3 => 0,
                4 => 1,
                _ => 2,
            };
            distance_within(said, wanted, allowed).map(|d| slips + d)
        });
        // The first wins a tie: names are longest first.
        if let Some(slips) = slips.filter(|slips| (1..fewest).contains(slips)) {
            fewest = slips;
            best = Some(Match { name, count, possessive: bare.is_some() });
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fix(text: &str, names: &[&str]) -> String {
        correct_custom_vocabulary(text, &names.iter().map(|n| n.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn ordinary_words_are_not_misheard_names() {
        assert_eq!(fix("that is the reason we went", &["Jason"]), "that is the reason we went");
        assert_eq!(fix("the notes say hello to you", &["Nodes", "Vote"]), "the notes say hello to you");
        assert_eq!(fix("hey you, look at the box", &["Hey Vox"]), "hey you, look at the box");
    }

    #[test]
    fn a_name_split_into_words_is_joined() {
        assert_eq!(fix("open tail scale and log in", &["Tailscale"]), "open Tailscale and log in");
        assert_eq!(fix("the tail-scale network", &["Tailscale"]), "the Tailscale network");
        assert_eq!(fix("on the tail, scale it up", &["Tailscale"]), "on the tail, scale it up");
        assert_eq!(fix("on the tail\nscale it up", &["Tailscale"]), "on the tail\nscale it up");
    }

    #[test]
    fn misheard_names_are_put_right() {
        assert_eq!(fix("tell rufar about it", &["Rufer"]), "tell Rufer about it");
        assert_eq!(fix("I met Josh Rufar at the shop", &["Josh Rufer"]), "I met Josh Rufer at the shop");
        assert_eq!(fix("we run Node js here", &["Node.js"]), "we run Node.js here");
    }

    #[test]
    fn possessives_and_punctuation_stay() {
        assert_eq!(fix("that is waylan's car.", &["Waylin"]), "that is Waylin's car.");
        assert_eq!(fix("that is waylin’s car.", &["Waylin"]), "that is Waylin’s car.");
        assert_eq!(fix("(Enoll) is here!", &["Enola"]), "(Enola) is here!");
    }

    /// The correction used to look at its own output again until nothing
    /// changed, which for a phrase ending in a full stop was never.
    #[test]
    fn a_phrase_ending_in_punctuation_is_written_once() {
        assert_eq!(fix("call smith co. today", &["Smith Co."]), "call Smith Co. today");
        assert_eq!(fix("call smith co today", &["Smith Co."]), "call Smith Co. today");
    }

    #[test]
    fn exact_matches_are_spelled_as_written() {
        assert_eq!(fix("open cursor and look", &["Cursor"]), "open Cursor and look");
        assert_eq!(fix("plan c is the one", &["C++"]), "plan c is the one");
    }

    #[test]
    fn another_language_gets_only_sure_matches() {
        assert_eq!(fix("ich habe raufer gesehen", &["Rufer"]), "ich habe raufer gesehen");
        assert_eq!(fix("ich habe rufer gesehen", &["Rufer"]), "ich habe Rufer gesehen");
    }
}
