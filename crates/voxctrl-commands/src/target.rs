//! Output-target commands: "Hey Carl, notes, buy milk" sends "buy milk" to
//! the target named "notes", whatever the hotkey was pointed at.

use crate::text::{bare_words, clean_payload, fold_case};
use crate::wake::{after_wake_word, WakeWords};

/// A target that can be named: its id and the label it is shown with. Either
/// may be said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetName<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub words: TargetWords,
}

impl<'a> TargetName<'a> {
    /// A target that takes the words said after its name.
    pub fn new(id: &'a str, label: &'a str) -> Self {
        Self { id, label, words: TargetWords::Required }
    }
}

/// Whether a target needs words after its name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TargetWords {
    #[default]
    Required,
    Optional,
    /// The name is the whole command. Said with more after it ("lock the door"
    /// for a target named "Lock"), it is not that command.
    None,
}

/// Words that may trail a command said on its own ("lock my screen, please").
const POLITE_WORDS: &[&str] = &["please", "now", "right", "thanks", "thank", "you", "for", "me"];

/// What follows a target's name as its payload, or `None` when the target
/// can't have been meant.
fn payload_for(words: TargetWords, post: &str) -> Option<String> {
    let payload = clean_payload(post);
    if words == TargetWords::Required {
        return Some(payload);
    }
    if bare_words(&payload).iter().all(|w| POLITE_WORDS.contains(&w.as_str())) {
        return Some(String::new());
    }
    (words == TargetWords::Optional).then_some(payload)
}

/// A target command: which target, and what to send it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetCommand {
    pub target_id: String,
    pub payload: String,
}

/// Words that may stand between the wake phrase and a target's name
/// ("add this to my notes", "can you put it in the journal").
const FILLER_WORDS: &[&str] = &[
    "add",
    "put",
    "send",
    "write",
    "save",
    "log",
    "append",
    "record",
    "post",
    "push",
    "dispatch",
    "deliver",
    "type",
    "copy",
    "place",
    "insert",
    "route",
    "direct",
    "pass",
    "transfer",
    "go",
    "get",
    "take",
    "set",
    "store",
    "keep",
    "this",
    "that",
    "it",
    "us",
    "me",
    "is",
    "them",
    "some",
    "these",
    "those",
    "message",
    "text",
    "note",
    "entry",
    "content",
    "data",
    "info",
    "information",
    "payload",
    "to",
    "in",
    "into",
    "for",
    "on",
    "at",
    "with",
    "from",
    "onto",
    "through",
    "my",
    "the",
    "a",
    "an",
    "our",
    "your",
    "its",
    "please",
    "can",
    "you",
    "could",
    "would",
    "i",
    "want",
    "like",
    "need",
    "have",
    "too",
    "2",
    "so",
    "just",
    "now",
    "here",
    "also",
];

fn only_fillers(pre: &str) -> bool {
    let cleaned = pre.trim_matches(|c: char| c.is_whitespace() || c.is_ascii_punctuation());
    if cleaned.is_empty() {
        return true;
    }
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    words.len() <= 10
        && words.iter().all(|word| {
            let w = word.trim_matches(|c: char| c.is_ascii_punctuation()).to_lowercase();
            w.is_empty() || FILLER_WORDS.contains(&w.as_str())
        })
}

/// The target named in `after` (what followed the wake phrase), with filler
/// allowed before the name, and what follows it as the payload. Longer names
/// are tried first, so "Personal Notes" wins over "Notes".
pub fn match_target(after: &str, targets: &[TargetName]) -> Option<TargetCommand> {
    let mut candidates: Vec<(&TargetName, &str)> = Vec::new();
    for target in targets {
        if !target.id.is_empty() {
            candidates.push((target, target.id));
        }
        if !target.label.is_empty() {
            candidates.push((target, target.label));
        }
    }
    candidates.sort_by_key(|(_, said)| std::cmp::Reverse(said.len()));

    let folded = fold_case(after);
    for (target, said) in candidates {
        let said = fold_case(said);
        let mut from = 0;
        while let Some(i) = folded[from..].find(&said) {
            let start = from + i;
            let end = start + said.len();
            let boundary = |c: Option<char>| c.is_none_or(|c| c.is_whitespace() || c.is_ascii_punctuation());
            if boundary(after[..start].chars().last())
                && boundary(after[end..].chars().next())
                && only_fillers(&after[..start])
            {
                if let Some(payload) = payload_for(target.words, &after[end..]) {
                    return Some(TargetCommand { target_id: target.id.to_string(), payload });
                }
            }
            // Step past the whole first character: names need not be ASCII.
            from = start + folded[start..].chars().next().map_or(1, char::len_utf8);
        }
    }
    None
}

/// `text` as a target command: the wake phrase, then a target's name.
pub fn parse_target_command(text: &str, wake: &WakeWords, targets: &[TargetName]) -> Option<TargetCommand> {
    match_target(after_wake_word(text, wake)?.rest, targets)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TARGETS: &[TargetName] = &[
        TargetName { id: "notes", label: "Notes", words: TargetWords::Required },
        TargetName { id: "personal", label: "Personal Notes", words: TargetWords::Required },
        TargetName { id: "say", label: "Speak", words: TargetWords::Required },
    ];

    fn parse(text: &str, wake: &WakeWords) -> Option<(String, String)> {
        parse_target_command(text, wake, TARGETS).map(|c| (c.target_id, c.payload))
    }
    fn hit(id: &str, payload: &str) -> Option<(String, String)> {
        Some((id.into(), payload.into()))
    }

    #[test]
    fn hey_vox_and_vox_control_name_a_target() {
        let vox = WakeWords::default();
        assert_eq!(parse("Hey Vox, notes buy milk", &vox), hit("notes", "buy milk"));
        assert_eq!(
            parse("VoxCtrl add this to my notes. What are you doing?", &vox),
            hit("notes", "What are you doing?")
        );
        assert_eq!(parse("Hey Vox, personal notes: call mum", &vox), hit("personal", "call mum"));
        assert_eq!(parse("Box control, speak, hello there", &vox), hit("say", "hello there"));
        assert_eq!(parse("Hey Vox, I emailed the notes", &vox), None);
        assert_eq!(parse("notes buy milk", &vox), None);
    }

    #[test]
    fn a_target_without_words_is_only_its_name() {
        let targets = [
            TargetName { id: "lock", label: "Lock", words: TargetWords::None },
            TargetName { id: "audio", label: "Switch Audio", words: TargetWords::Optional },
        ];
        let parse =
            |text: &str| parse_target_command(text, &WakeWords::default(), &targets).map(|c| (c.target_id, c.payload));
        assert_eq!(parse("Hey Vox, lock."), hit("lock", ""));
        assert_eq!(parse("Hey Vox, could you lock now, please?"), hit("lock", ""));
        assert_eq!(parse("Hey Vox, lock the door"), None);
        assert_eq!(parse("Hey Vox, switch audio please"), hit("audio", ""));
        assert_eq!(parse("Hey Vox, switch audio, headphones"), hit("audio", "headphones"));
        // A target that takes words keeps polite ones: they may be the note.
        assert_eq!(super::tests::parse("Hey Vox, notes, thank you", &WakeWords::default()), hit("notes", "thank you"));
    }

    #[test]
    fn hey_and_the_agents_name_name_a_target_too() {
        let carl = WakeWords::named("Carl");
        assert_eq!(parse("Hey Carl, notes, buy milk", &carl), hit("notes", "buy milk"));
        assert_eq!(parse("Vox Control notes buy milk", &carl), hit("notes", "buy milk"));
        assert_eq!(parse("Hey Vox, notes buy milk", &carl), None);
    }
}
