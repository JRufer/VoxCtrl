//! Reference copies of the pre-optimization implementations, kept only for the
//! differential test below. Verbatim from 6195ee0, but for the brand pattern,
//! which no longer spans a line break.
// Verbatim, so they are exempt from lints as well as from use.
#![allow(dead_code, clippy::all)]
use regex::Regex;
use std::collections::HashMap;

/// Classic Levenshtein (edit) distance between two strings, computed over
/// `char`s rather than bytes so it works correctly with non-ASCII input.
pub fn ref_levenshtein_distance(s1: &str, s2: &str) -> usize {
    let s1_chars: Vec<char> = s1.chars().collect();
    let s2_chars: Vec<char> = s2.chars().collect();
    let len1 = s1_chars.len();
    let len2 = s2_chars.len();

    let mut dp = vec![vec![0; len2 + 1]; len1 + 1];

    for i in 0..=len1 {
        dp[i][0] = i;
    }
    for j in 0..=len2 {
        dp[0][j] = j;
    }

    for i in 1..=len1 {
        for j in 1..=len2 {
            if s1_chars[i - 1] == s2_chars[j - 1] {
                dp[i][j] = dp[i - 1][j - 1];
            } else {
                dp[i][j] = 1 + std::cmp::min(
                    dp[i - 1][j - 1], // substitution
                    std::cmp::min(
                        dp[i - 1][j], // deletion
                        dp[i][j - 1], // insertion
                    ),
                );
            }
        }
    }

    dp[len1][len2]
}

/// Replaces short trigger words/phrases in `text` with their configured
/// expansions (case-insensitive, word-boundary matched). Used for both
/// dictation snippets (STT output) and spoken-text shortcuts (TTS input).
pub fn ref_expand_snippets(text: &str, snippets: &HashMap<String, String>) -> String {
    if snippets.is_empty() {
        return text.to_string();
    }
    let mut result = text.to_string();
    // Longest trigger first, like the real implementation: with overlapping
    // triggers, iterating a HashMap directly would make the winner depend on
    // this run's hash seed and the two would disagree at random.
    for (trigger, expansion) in crate::longest_first(snippets) {
        if let Ok(re) = Regex::new(&crate::trigger_pattern(trigger)) {
            result = re.replace_all(&result, expansion.as_str()).to_string();
        }
    }
    result
}

/// Rewrites a mis-heard "<word> control" to the brand name.
pub fn ref_normalize_brand_name(text: &str) -> String {
    let mut result = text.to_string();

    // Dynamic VoxCtrl brand homophone fallback
    // Matches any remaining "<word> control/ctrl" phrase within edit distance <= 3 of "vox control"
    if let Ok(re_ctrl) = Regex::new(r"(?i)\b[a-z0-9'-]{2,}[^\S\r\n]+(control|ctrl|ctl|kontrol)\b") {
        result = re_ctrl
            .replace_all(&result, |caps: &regex::Captures| {
                let matched = caps.get(0).unwrap().as_str();
                let matched_lower = matched.to_lowercase();
                let is_already_brand = matched == "VoxCtrl" || matched == "Vox Ctrl" || matched_lower == "vox ctrl";
                let dist = ref_levenshtein_distance(&matched_lower, "vox control");
                if !is_already_brand && dist <= 1 {
                    "VoxCtrl".to_string()
                } else {
                    matched.to_string()
                }
            })
            .to_string();
    }

    result
}

#[cfg(test)]
mod differential {
    use super::*;
    use crate::{expand_snippets, levenshtein_distance, normalize_brand_name};

    /// Deterministic pseudo-random corpus generator.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
            xs[(self.next() % xs.len() as u64) as usize]
        }
    }

    const WORDS: &[&str] = &[
        "VoxCtrl", "Voxctrl", "voxctrl", "vox", "control", "ctrl", "say", "Say", "hello", "Waylin", "waylan", "Rufer",
        "notes", "note", "the", "a", "kenz", "Kenz", "Enola", "hi", "send", "to", "my", "Vox", "Control", "kontrol",
        "naive", "naïve",
    ];
    const PUNCT: &[&str] = &["", ".", ",", "!", "?", ". "];

    fn corpus(rng: &mut Rng, n: usize) -> String {
        let mut s = String::new();
        for i in 0..n {
            if i > 0 {
                s.push(' ');
            }
            s.push_str(rng.pick(WORDS));
            s.push_str(rng.pick(PUNCT));
        }
        s
    }

    #[test]
    fn brand_repair_matches_the_original() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for _ in 0..4000 {
            let n = 1 + (rng.next() % 8) as usize;
            let text = corpus(&mut rng, n);
            assert_eq!(normalize_brand_name(&text), ref_normalize_brand_name(&text), "brand repair diverged: {text:?}");
        }
    }

    #[test]
    fn snippet_expansion_matches_the_original() {
        let mut rng = Rng(0x2545_F491_4F6C_DD1D);
        for _ in 0..2000 {
            let n = 1 + (rng.next() % 8) as usize;
            let text = corpus(&mut rng, n);
            let mut snippets = HashMap::new();
            for _ in 0..(rng.next() % 3) {
                snippets.insert(rng.pick(WORDS).to_string(), rng.pick(WORDS).to_string());
            }
            assert_eq!(
                expand_snippets(&text, &snippets),
                ref_expand_snippets(&text, &snippets),
                "snippet expansion diverged\n  text: {text:?}\n  snippets: {snippets:?}"
            );
        }
    }

    #[test]
    fn distance_matches_the_original() {
        let mut rng = Rng(0xDEAD_BEEF_CAFE_F00D);
        for _ in 0..4000 {
            let a = rng.pick(WORDS);
            let b = rng.pick(WORDS);
            assert_eq!(
                levenshtein_distance(a, b),
                ref_levenshtein_distance(a, b),
                "distance diverged for {a:?} vs {b:?}"
            );
        }
    }
}
