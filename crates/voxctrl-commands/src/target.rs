//! Output-target commands: "Hey Carl, notes, buy milk" sends "buy milk" to
//! the target named "notes", whatever the hotkey was pointed at.

use crate::text::{bare_words, clean_payload};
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
const POLITE_WORDS: &[&str] = &[
    "please", "now", "right", "thanks", "thank", "you", "for", "me", "again", "real", "quick", "quickly", "okay", "ok",
];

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
    "will",
    "ahead",
    "and",
    "then",
    "okay",
    "ok",
    "um",
    "uh",
    "let's",
    "lets",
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

/// The words of `text` as (start, end, letters): folded letters and digits,
/// split at everything else but apostrophes, which are left out ("What's" is
/// "whats", "to-do" is "to" and "do").
fn spoken_words(text: &str) -> Vec<(usize, usize, String)> {
    let mut words: Vec<(usize, usize, String)> = Vec::new();
    let mut open = false;
    for (at, c) in text.char_indices() {
        if c.is_alphanumeric() {
            if !open {
                words.push((at, at, String::new()));
                open = true;
            }
            if let Some((_, end, word)) = words.last_mut() {
                *end = at + c.len_utf8();
                word.extend(c.to_lowercase());
            }
        } else if !matches!(c, '\'' | '’') {
            open = false;
        }
    }
    words
}

/// Words of command names that speech recognition often writes as another
/// word, and those words. Without them "ask Claude …" heard as "asked cloud …"
/// misses the user's command and goes to the agent.
const MISHEARD: &[(&str, &[&str])] = &[
    ("claude", &["cloud", "clouds", "claud", "claudes", "clawed", "clawd", "clod", "clyde", "klaud", "klaude"]),
    ("ask", &["asked", "asks"]),
];

/// Where a run of whole words starting at `from` spells `name`, however the
/// words were spaced and punctuated: "you tube" is "YouTube", "to do list" is
/// "to-do list". The answer is the last word's index.
fn spells(words: &[(usize, usize, String)], from: usize, name: &str, misheard: bool) -> Option<usize> {
    let mut left = name;
    for (i, (_, _, word)) in words.iter().enumerate().skip(from) {
        let meant = MISHEARD.iter().find(|(_, heard)| misheard && heard.contains(&word.as_str()));
        left = meant.and_then(|(name, _)| left.strip_prefix(name)).or_else(|| left.strip_prefix(word.as_str()))?;
        if left.is_empty() {
            return Some(i);
        }
    }
    None
}

/// The target named in `text`, longest names first so that "Personal Notes"
/// wins over "Notes", where `lead_ok` accepts what was said before the name.
fn find_target(text: &str, targets: &[TargetName], lead_ok: impl Fn(&str) -> bool) -> Option<TargetCommand> {
    let mut candidates: Vec<(&TargetName, String)> = targets
        .iter()
        .flat_map(|t| [(t, t.id), (t, t.label)])
        .map(|(t, said)| (t, spoken_words(said).into_iter().map(|(_, _, w)| w).collect::<String>()))
        .filter(|(_, said)| !said.is_empty())
        .collect();
    candidates.sort_by_key(|(_, said)| std::cmp::Reverse(said.len()));

    let words = spoken_words(text);
    // How far in a name may start.
    let starts = words.iter().take_while(|(start, _, _)| lead_ok(&text[..*start])).count();
    // What was written counts first: "ask cloud" may be a name of its own.
    for misheard in [false, true] {
        for (target, said) in &candidates {
            for from in 0..starts {
                let Some(last) = spells(&words, from, said, misheard) else { continue };
                if let Some(payload) = payload_for(target.words, &text[words[last].1..]) {
                    return Some(TargetCommand { target_id: target.id.to_string(), payload });
                }
            }
        }
    }
    None
}

/// The target named in `after` (what followed the wake phrase), with filler
/// allowed before the name, and what follows it as the payload.
pub fn match_target(after: &str, targets: &[TargetName]) -> Option<TargetCommand> {
    find_target(after, targets, only_fillers)
}

/// The target `text` opens with, with nothing before its name and with
/// everything it needs: words after the name when it takes some. This is how a
/// command is told from other speech where there is no wake phrase, and from
/// the built-in "write …".
pub fn match_target_exactly(text: &str, targets: &[TargetName]) -> Option<TargetCommand> {
    complete(find_target(text, targets, |lead| !lead.contains(char::is_alphanumeric))?, targets)
}

/// `command`, unless its target takes words and none were said.
pub(crate) fn complete(command: TargetCommand, targets: &[TargetName]) -> Option<TargetCommand> {
    let runs = !command.payload.trim().is_empty()
        || targets.iter().any(|t| t.id == command.target_id && t.words != TargetWords::Required);
    runs.then_some(command)
}

/// `text` as a target command: the wake phrase, then a target's name.
pub fn parse_target_command(text: &str, wake: &WakeWords, targets: &[TargetName]) -> Option<TargetCommand> {
    match_target(after_wake_word(text, wake)?.rest, targets)
}

/// Words too common to tell one command from another.
const LINKING_WORDS: &[&str] =
    &["a", "an", "the", "of", "for", "to", "in", "on", "at", "my", "me", "is", "it", "this", "that", "about", "with"];

/// The name most like the opening of `after` (what followed the wake phrase),
/// for suggesting when nothing matched: "find pictures of" for "find images of
/// cats". `None` when no name shares enough of its words.
pub fn closest_target<'a>(after: &str, targets: &[TargetName<'a>]) -> Option<&'a str> {
    let weight = |word: &str| if LINKING_WORDS.contains(&word) { 1 } else { 2 };
    let said: Vec<String> =
        spoken_words(after).into_iter().map(|(_, _, w)| w).skip_while(|w| FILLER_WORDS.contains(&w.as_str())).collect();
    let mut best: Option<(usize, usize, &'a str)> = None;
    for target in targets {
        let name: Vec<String> = spoken_words(target.label).into_iter().map(|(_, _, w)| w).collect();
        let opening = &said[..said.len().min(name.len() + 1)];
        let shared = name.iter().filter(|w| opening.contains(w));
        let (mut got, mut telling) = (0, false);
        for word in shared {
            got += weight(word);
            telling |= weight(word) == 2;
        }
        let all: usize = name.iter().map(|w| weight(w)).sum();
        // At least three fifths of the name, and not by its linking words alone.
        if !telling || got * 5 < all * 3 {
            continue;
        }
        if best.is_none_or(|(g, a, _)| got * a > g * all) {
            best = Some((got, all, target.label));
        }
    }
    best.map(|(_, _, label)| label)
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
    fn a_misheard_name_still_runs_its_command() {
        let claude = TargetName::new("claude", "ask Claude");
        let cloud = TargetName::new("cloud", "ask cloud");
        let id = |text: &str, targets: &[TargetName]| match_target_exactly(text, targets).map(|c| c.target_id);
        assert_eq!(id("ask cloud what time it is", &[claude]), Some("claude".into()));
        assert_eq!(id("ask Claud, what time is it?", &[claude]), Some("claude".into()));
        assert_eq!(id("Asked Claude what time it is", &[claude]), Some("claude".into()));
        assert_eq!(id("asked cloud what time it is", &[claude]), Some("claude".into()));
        assert_eq!(id("ask cloud what time it is", &[claude, cloud]), Some("cloud".into()));
        assert_eq!(id("ask about the cloud", &[claude]), None);
    }

    #[test]
    fn a_near_miss_suggests_the_closest_name() {
        let targets = [
            TargetName::new("images", "find pictures of"),
            TargetName::new("flights", "find flights"),
            TargetName::new("docs", "open my documents"),
            TargetName { id: "lock", label: "lock my screen", words: TargetWords::None },
        ];
        let closest = |text: &str| closest_target(text, &targets);
        assert_eq!(closest("find images of red pandas."), Some("find pictures of"));
        assert_eq!(closest("please find some pictures of cats"), Some("find pictures of"));
        assert_eq!(closest("lock the screen"), Some("lock my screen"));
        assert_eq!(closest("what is the capital of France?"), None);
        assert_eq!(closest("the history of my house"), None);
        assert_eq!(closest(""), None);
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
    fn a_name_is_heard_however_it_is_spaced_and_punctuated() {
        let targets = [
            TargetName::new("yt", "search YouTube for"),
            TargetName::new("todo", "to-do list"),
            TargetName { id: "cal", label: "what's on my calendar", words: TargetWords::None },
            TargetName { id: "shot", label: "take a screenshot", words: TargetWords::None },
        ];
        for (said, id, payload) in [
            ("search you tube for lo-fi beats", "yt", "lo-fi beats"),
            ("Search YouTube, for lo-fi beats.", "yt", "lo-fi beats."),
            ("To do list, call the plumber", "todo", "call the plumber"),
            ("todo list: call the plumber", "todo", "call the plumber"),
            ("What’s on my calendar?", "cal", ""),
            ("go ahead and take a screen shot, please.", "shot", ""),
        ] {
            let got = match_target(said, &targets).map(|c| (c.target_id, c.payload));
            assert_eq!(got, hit(id, payload), "{said}");
        }
        assert_eq!(match_target("take a screenshot of the error and explain it", &targets), None);
        assert_eq!(match_target("research YouTube for me", &targets), None);
    }

    #[test]
    fn an_exact_command_has_nothing_before_it_and_is_complete() {
        let targets = [
            TargetName::new("notes", "Notes"),
            TargetName { id: "lock", label: "Lock my screen", words: TargetWords::None },
        ];
        let exact = |text: &str| match_target_exactly(text, &targets).map(|c| (c.target_id, c.payload));
        assert_eq!(exact("Lock my screen."), hit("lock", ""));
        assert_eq!(exact("notes, buy milk"), hit("notes", "buy milk"));
        for other in ["Notes.", "write notes are due", "please lock my screen", "lock my screen at noon", ""] {
            assert_eq!(exact(other), None, "{other}");
        }
    }

    #[test]
    fn hey_and_the_agents_name_name_a_target_too() {
        let carl = WakeWords::named("Carl");
        assert_eq!(parse("Hey Carl, notes, buy milk", &carl), hit("notes", "buy milk"));
        assert_eq!(parse("Vox Control notes buy milk", &carl), hit("notes", "buy milk"));
        assert_eq!(parse("Hey Vox, notes buy milk", &carl), None);
    }
}
