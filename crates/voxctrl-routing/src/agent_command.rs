//! Voice commands for an AI agent: "Hey Vox, send this to Hermes …",
//! "Hey Vox, reply to Hermes …", "Hey Vox, new Hermes conversation …",
//! "Hey Vox, done with Hermes", "Hey Vox, stop". See docs/agents.md.
//!
//! Like output targets, nothing here matches without the wake word, so
//! ordinary dictation that happens to mention the agent is never sent to it.
//! VoxCtrl Keys carries the same rules in Kotlin (`AgentCommand.kt` there);
//! the cases in this file's tests are the shared ones, so change both.

use crate::targets::{after_wake_word, clean_payload, fold_case, words_with_offsets};
use voxctrl_text::levenshtein_distance;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentCommand {
    /// Send `text`, continuing the conversation unless `new_conversation`.
    Send { text: String, new_conversation: bool },
    /// Continue the last conversation, whenever it was.
    Reply { text: String },
    /// Close the reply window and end the conversation.
    End,
    /// Stop the reply being spoken; a second one stops the agent's run.
    Stop,
}

/// How far into what follows the wake word the agent's name may start:
/// "can you please send this message over to Hermes" is about the limit of
/// a natural lead-in.
const MAX_WORDS_BEFORE_NAME: usize = 9;

/// Words that may stand between the wake word and the agent's name in a plain
/// "send": the verbs people use for it, and filler.
const SEND_WORDS: &[&str] = &[
    "send", "tell", "ask", "message", "text", "ping", "pass", "forward", "give", "say", "this", "that", "it", "to",
    "over", "on", "for", "the", "a", "my", "please", "can", "could", "would", "you", "just", "hey", "ok", "okay",
    "and", "let", "know", "have", "get",
];
const REPLY_WORDS: &[&str] = &["reply", "respond", "answer", "back"];
const NEW_WORDS: &[&str] = &["new", "fresh", "start", "begin", "another"];
const END_WORDS: &[&str] = &["done", "finished", "finish", "end", "close", "goodbye", "bye", "through"];
/// After the name in "new Hermes conversation" and "end the Hermes chat".
const CONVERSATION_WORDS: &[&str] = &["conversation", "chat", "thread", "session"];
const STOP_PHRASES: &[&str] =
    &["stop", "stop talking", "stop speaking", "be quiet", "quiet", "shut up", "cancel", "cancel that", "stop that"];

fn bare(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric()).to_string()
}

/// The ways speech recognition writes the agent's name. "Hermes" comes out as
/// two words, with an apostrophe, or as a near-homophone often enough to
/// matter; any other name gets a one-letter tolerance when it is long enough
/// for that not to match ordinary words.
fn name_variants(name: &str) -> Vec<Vec<String>> {
    let words: Vec<String> = fold_case(name).split_whitespace().map(bare).filter(|w| !w.is_empty()).collect();
    let mut variants = vec![words.clone()];
    if words.len() == 1 && words[0] == "hermes" {
        for heard in ["her mess", "her miss", "hermies", "hermis", "hermez", "hermès", "hermees", "herms", "hermy's"] {
            variants.push(heard.split_whitespace().map(str::to_string).collect());
        }
    }
    variants
}

fn word_is_name(word: &str, name: &str) -> bool {
    let word = word.strip_suffix("'s").or_else(|| word.strip_suffix("’s")).unwrap_or(word);
    word == name || (name.chars().count() >= 5 && levenshtein_distance(word, name) <= 1)
}

/// Where the agent's name sits in `words`: `(first word, one past the last)`.
fn find_name(words: &[String], name: &str) -> Option<(usize, usize)> {
    let variants = name_variants(name);
    for start in 0..words.len().min(MAX_WORDS_BEFORE_NAME + 1) {
        for variant in &variants {
            let end = start + variant.len();
            if variant.is_empty() || end > words.len() {
                continue;
            }
            let matches = if variant.len() == 1 {
                word_is_name(&words[start], &variant[0])
            } else {
                words[start..end].iter().zip(variant).all(|(w, v)| w == v)
            };
            if matches {
                return Some((start, end));
            }
        }
    }
    None
}

/// Parse `text` as a command for the agent called `agent_name`. `None` when it
/// has no wake word or is about something else, so it can go on to be matched
/// against output targets or dictated.
pub fn parse_agent_command(text: &str, agent_name: &str) -> Option<AgentCommand> {
    let after = after_wake_word(text)?;
    let folded = fold_case(after);
    let spans = words_with_offsets(&folded);
    let words: Vec<String> = spans.iter().map(|(_, w)| bare(w)).collect();

    let spoken: Vec<&str> = words.iter().map(String::as_str).filter(|w| !w.is_empty()).collect();
    if STOP_PHRASES.contains(&spoken.join(" ").as_str()) {
        return Some(AgentCommand::Stop);
    }

    let (name_start, mut name_end) = find_name(&words, agent_name)?;
    let before: Vec<&str> = words[..name_start].iter().map(String::as_str).filter(|w| !w.is_empty()).collect();
    let has = |set: &[&str]| before.iter().any(|w| set.contains(w));
    let known = |w: &&str| {
        SEND_WORDS.contains(w)
            || REPLY_WORDS.contains(w)
            || NEW_WORDS.contains(w)
            || END_WORDS.contains(w)
            || CONVERSATION_WORDS.contains(w)
            || *w == "with"
            || *w == "talking"
    };
    // An unexpected word before the name means this sentence is about
    // something else ("hey vox notes I emailed Hermes yesterday").
    if !before.iter().all(known) {
        return None;
    }
    // "new Hermes conversation": the word after the name belongs to the command.
    if words.get(name_end).is_some_and(|w| CONVERSATION_WORDS.contains(&w.as_str()))
        && (has(NEW_WORDS) || has(END_WORDS))
    {
        name_end += 1;
    }
    let rest_start = spans.get(name_end).map_or(after.len(), |(offset, _)| *offset);
    let payload = clean_payload(&after[rest_start..]);

    if has(END_WORDS) {
        // "done with Hermes" and nothing more; with more, it is a message
        // that happens to start that way.
        return payload.is_empty().then_some(AgentCommand::End);
    }
    if payload.is_empty() {
        return None;
    }
    if has(NEW_WORDS) {
        return Some(AgentCommand::Send { text: payload, new_conversation: true });
    }
    if has(REPLY_WORDS) {
        return Some(AgentCommand::Reply { text: payload });
    }
    Some(AgentCommand::Send { text: payload, new_conversation: false })
}

/// What a dictation inside the reply window, or while the agent waits for an
/// approval, means as a yes or no. `None` when it is neither.
pub fn parse_yes_no(text: &str) -> Option<bool> {
    let folded = fold_case(text);
    let words: Vec<String> = folded.split_whitespace().map(bare).filter(|w| !w.is_empty()).collect();
    let said = words.join(" ");
    const YES: &[&str] = &[
        "yes",
        "yeah",
        "yep",
        "yup",
        "approve",
        "approved",
        "go ahead",
        "do it",
        "ok",
        "okay",
        "sure",
        "confirm",
        "yes please",
        "yes go ahead",
        "yes do it",
        "allow",
        "allow it",
        "run it",
    ];
    const NO: &[&str] = &[
        "no",
        "nope",
        "deny",
        "denied",
        "don't",
        "do not",
        "cancel",
        "stop",
        "no thanks",
        "no don't",
        "don't do it",
        "do not do it",
        "reject",
        "never mind",
        "nevermind",
    ];
    if YES.contains(&said.as_str()) {
        Some(true)
    } else if NO.contains(&said.as_str()) {
        Some(false)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(text: &str) -> Option<AgentCommand> {
        Some(AgentCommand::Send { text: text.into(), new_conversation: false })
    }

    #[test]
    fn the_ways_people_say_send_this_to_hermes() {
        for said in [
            "Hey Vox, send this to Hermes: check whether the backup ran",
            "Hey Vox tell Hermes check whether the backup ran",
            "hey vox, ask hermes, check whether the backup ran",
            "Vox Control, can you please send this to Hermes. check whether the backup ran",
            "Okay, hey Vox, message Hermes check whether the backup ran",
            "VoxCtrl Hermes, check whether the backup ran",
        ] {
            assert_eq!(parse_agent_command(said, "Hermes"), send("check whether the backup ran"), "{said}");
        }
    }

    #[test]
    fn mishearings_of_the_name_still_reach_it() {
        for said in [
            "Hey Vox, tell her mess the build is green",
            "Hey Vox, tell Hermies the build is green",
            "Hey Vox, tell Hermès the build is green",
            "Hey Vox, tell Hermis the build is green",
            "Hey box, tell Hermes the build is green",
        ] {
            assert_eq!(parse_agent_command(said, "Hermes"), send("the build is green"), "{said}");
        }
    }

    #[test]
    fn replies_new_conversations_endings_and_stops() {
        assert_eq!(
            parse_agent_command("Hey Vox, reply to Hermes: yes, use the second one", "Hermes"),
            Some(AgentCommand::Reply { text: "yes, use the second one".into() })
        );
        assert_eq!(
            parse_agent_command("Hey Vox, new Hermes conversation. What's on my calendar?", "Hermes"),
            Some(AgentCommand::Send { text: "What's on my calendar?".into(), new_conversation: true })
        );
        assert_eq!(
            parse_agent_command("Hey Vox, start a new conversation with Hermes, what's on my calendar", "Hermes"),
            Some(AgentCommand::Send { text: "what's on my calendar".into(), new_conversation: true })
        );
        for said in ["Hey Vox, done with Hermes.", "Hey Vox, end the Hermes conversation", "hey vox goodbye hermes"] {
            assert_eq!(parse_agent_command(said, "Hermes"), Some(AgentCommand::End), "{said}");
        }
        for said in ["Hey Vox, stop.", "Hey Vox stop talking", "Vox control, be quiet"] {
            assert_eq!(parse_agent_command(said, "Hermes"), Some(AgentCommand::Stop), "{said}");
        }
    }

    #[test]
    fn ordinary_dictation_and_other_commands_are_left_alone() {
        for said in [
            // No wake word.
            "Tell Hermes the build is green",
            "I asked Hermes about it yesterday",
            // A wake word, but the sentence is about something else.
            "Hey Vox, notes I emailed Hermes yesterday about the build",
            "Hey Vox, add this to my notes: tell Hermes about the build",
            // The name with nothing to send.
            "Hey Vox, tell Hermes",
            // Stop needs to be the whole command.
            "Hey Vox, stop the presses and tell everyone",
        ] {
            assert_eq!(parse_agent_command(said, "Hermes"), None, "{said}");
        }
    }

    #[test]
    fn another_agent_name_works_the_same_way() {
        assert_eq!(parse_agent_command("Hey Vox, ask Jarvis what time it is", "Jarvis"), send("what time it is"));
        assert_eq!(parse_agent_command("Hey Vox, ask Jarvas what time it is", "Jarvis"), send("what time it is"));
        // Short names get no tolerance: "Al" must not match "all".
        assert_eq!(parse_agent_command("Hey Vox, tell all of them hello", "Al"), None);
    }

    #[test]
    fn yes_and_no_for_approvals() {
        for yes in ["Yes.", "yeah", "Approve", "Go ahead.", "Okay", "yes, go ahead"] {
            assert_eq!(parse_yes_no(yes), Some(true), "{yes}");
        }
        for no in ["No.", "nope", "Deny", "don't do it", "Cancel."] {
            assert_eq!(parse_yes_no(no), Some(false), "{no}");
        }
        for neither in ["", "yes and also delete the logs", "what does that do", "maybe"] {
            assert_eq!(parse_yes_no(neither), None, "{neither}");
        }
    }
}
