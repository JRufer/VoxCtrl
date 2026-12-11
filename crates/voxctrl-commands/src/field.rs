//! Requests to put the agent's words into the text field instead of speaking
//! them: "type that", "type a shorter version", "make it more formal".
//!
//! These are parsed only from what is already going to the agent (the reply
//! window, agent mode on the phone, or the payload of "Hey Carl, …"), plus a
//! few exact phrases right after the wake phrase ("Hey Carl, type that").

use crate::wake::{after_wake_word, WakeWords};

/// What a request asks of the text field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldCommand {
    /// Type the agent's last reply as it is. Nothing is sent to the agent.
    TypeLast,
    /// Ask the agent for text to type ("type a shorter version"): the request as said.
    Type { request: String },
    /// Ask the agent to rewrite text already in the field. `whole` is the
    /// entire field; otherwise just what the agent typed last. The rewrite is
    /// spoken and only goes into the field after a yes.
    Rewrite { request: String, whole: bool },
}

const FILLERS: &[&str] = &[
    "okay", "ok", "so", "now", "and", "then", "please", "alright", "right", "hey", "oh", "um", "uh", "well",
    "actually", "just",
];
const MODALS: &[&str] = &["can", "could", "would", "will"];
const TRAILERS: &[&str] = &["please", "thanks", "now"];
const TYPE_VERBS: &[&str] = &["type", "paste", "insert", "enter"];
const LAST_OBJECTS: &[&[&str]] = &[
    &["what", "you", "just", "said"],
    &["what", "you", "said"],
    &["that", "answer"],
    &["that", "reply"],
    &["your", "answer"],
    &["the", "answer"],
    &["your", "reply"],
    &["the", "reply"],
    &["that"],
    &["it"],
    &["this"],
];
/// Words that may follow "type that" without changing what is typed.
const PLACE_WORDS: &[&str] =
    &["out", "in", "into", "down", "here", "there", "the", "field", "text", "box", "for", "me", "up", "my"];
const FIELD_WORDS: &[&str] = &["field", "box", "here", "there"];
const EDIT_VERBS: &[&str] = &[
    "change",
    "rewrite",
    "reword",
    "rephrase",
    "edit",
    "fix",
    "shorten",
    "lengthen",
    "simplify",
    "expand",
    "redo",
    "correct",
    "tidy",
    "clean",
    "replace",
    "make",
    "add",
    "remove",
    "delete",
    "cut",
    "trim",
    "translate",
    "proofread",
    "polish",
    "capitalize",
    "swap",
];
/// Edit verbs that, after the agent has typed something, can only mean that text.
const TEXT_ONLY_VERBS: &[&str] =
    &["rewrite", "reword", "rephrase", "shorten", "lengthen", "simplify", "proofread", "polish", "capitalize"];
const POINTING_WORDS: &[&str] = &["it", "that", "this", "them"];
/// Phrases that point at the field as a whole.
const WHOLE_FIELD: &[&str] = &[
    "my text",
    "the field",
    "text field",
    "text box",
    "what i wrote",
    "what i typed",
    "what i said",
    "my message",
    "my sentence",
    "my draft",
    "my note",
    "my email",
    "everything",
    "whole thing",
    "the whole",
    "all of it",
    "all the text",
    "entire",
];
/// Phrases that point at text, but not necessarily all of it.
const TEXT_WORDS: &[&str] = &[
    "the text",
    "what you wrote",
    "what you typed",
    "the message",
    "the sentence",
    "the draft",
    "the note",
    "the email",
    "spelling",
    "grammar",
    "punctuation",
    "wording",
];

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’')
                .replace('’', "'")
                .trim_matches('\'')
                .to_string()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

fn is_in(word: &str, set: &[&str]) -> bool {
    set.contains(&word)
}

/// The words without leading fillers, "can you", the agent's name, and trailing courtesies.
fn core<'a>(w: &'a [String], name: &[String]) -> &'a [String] {
    let (mut start, mut end) = (0, w.len());
    loop {
        if start >= end {
            break;
        }
        if is_in(&w[start], FILLERS) || w[start] == "to" {
            start += 1;
        } else if is_in(&w[start], MODALS) && w.get(start + 1).is_some_and(|n| n == "you") {
            start += 2;
        } else if !name.is_empty() && start + name.len() <= end && w[start..start + name.len()] == *name {
            start += name.len();
        } else {
            break;
        }
    }
    loop {
        if end <= start {
            break;
        }
        if is_in(&w[end - 1], TRAILERS) {
            end -= 1;
        } else if end >= start + 2 && (courtesy_for_me(w, start, end) || (w[end - 2] == "thank" && w[end - 1] == "you"))
        {
            end -= 2;
        } else {
            break;
        }
    }
    &w[start.min(end)..end]
}

/// A closing "for me" that is a courtesy, not part of "type that out for me here".
fn courtesy_for_me(w: &[String], start: usize, end: usize) -> bool {
    w[end - 2] == "for" && w[end - 1] == "me" && !(end >= start + 3 && is_in(&w[end - 3], PLACE_WORDS))
}

fn starts_with(w: &[String], at: usize, phrase: &[&str]) -> bool {
    at + phrase.len() <= w.len() && phrase.iter().enumerate().all(|(i, p)| w[at + i] == *p)
}

/// "that", "your answer", "Hermes's answer", "what Hermes said": how many words, or 0.
fn last_object(w: &[String], at: usize, name: &[String]) -> usize {
    if let Some(o) = LAST_OBJECTS.iter().find(|o| starts_with(w, at, o)) {
        return o.len();
    }
    if let Some((last, first)) = name.split_last() {
        let mut possessive: Vec<String> = first.to_vec();
        possessive.push(format!("{last}'s"));
        for noun in ["answer", "reply"] {
            let mut o = possessive.clone();
            o.push(noun.to_string());
            if at + o.len() <= w.len() && w[at..at + o.len()] == o[..] {
                return o.len();
            }
        }
        let mut said = vec!["what".to_string()];
        said.extend(name.iter().cloned());
        said.push("said".to_string());
        if at + said.len() <= w.len() && w[at..at + said.len()] == said[..] {
            return said.len();
        }
    }
    0
}

/// "type that", "paste it in the field", "write that down", "put that in here".
fn is_type_last(w: &[String], name: &[String]) -> bool {
    let Some(verb) = w.first() else { return false };
    let object = last_object(w, 1, name);
    if object == 0 {
        return false;
    }
    let tail = &w[1 + object..];
    if !tail.iter().all(|t| is_in(t, PLACE_WORDS)) {
        return false;
    }
    match verb.as_str() {
        v if is_in(v, TYPE_VERBS) => true,
        "write" => tail.iter().any(|t| t == "down" || t == "out"),
        "put" => tail.iter().any(|t| t == "in" || t == "into" || is_in(t, FIELD_WORDS)),
        _ => false,
    }
}

fn has(joined: &str, phrases: &[&str]) -> bool {
    let padded = format!(" {joined} ");
    phrases.iter().any(|p| padded.contains(&format!(" {p} ")))
}

/// What `text` asks of the text field, or `None` when it is an ordinary
/// message for the agent. `has_typed` says the agent has typed into the field
/// in this conversation; `can_rewrite` is false where the field cannot be read
/// (this desktop app), so no rewrite is recognised.
pub fn parse_field_command(text: &str, agent_name: &str, has_typed: bool, can_rewrite: bool) -> Option<FieldCommand> {
    let all = words(text);
    let name = words(agent_name);
    let w = core(&all, &name);
    let verb = w.first()?.as_str();
    if is_type_last(w, &name) {
        return Some(FieldCommand::TypeLast);
    }
    let request = text.trim().to_string();
    if is_in(verb, TYPE_VERBS) && w.len() > 1 {
        return Some(FieldCommand::Type { request });
    }
    if verb == "put" && w.iter().any(|t| is_in(t, FIELD_WORDS)) {
        return Some(FieldCommand::Type { request });
    }
    if !can_rewrite || !is_in(verb, EDIT_VERBS) {
        return None;
    }
    let joined = w.join(" ");
    let whole = has(&joined, WHOLE_FIELD);
    let about_text = whole || has(&joined, TEXT_WORDS);
    let pointing = w[1..].iter().any(|t| is_in(t, POINTING_WORDS));
    if verb == "make" && !(about_text || (has_typed && w.get(1).is_some_and(|t| is_in(t, POINTING_WORDS)))) {
        return None;
    }
    let rewrite = about_text || (has_typed && (is_in(verb, TEXT_ONLY_VERBS) || pointing));
    rewrite.then_some(FieldCommand::Rewrite { request, whole: whole || !has_typed })
}

/// "Hey Carl, type that": only the exact type-it-as-it-is phrases, right after the wake phrase.
pub fn parse_field_command_after_wake_word(text: &str, wake: &WakeWords) -> Option<FieldCommand> {
    let after = after_wake_word(text, wake)?.rest;
    let all = words(after);
    let name = wake.name_words();
    is_type_last(core(&all, name), name).then_some(FieldCommand::TypeLast)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str, has_typed: bool, can_rewrite: bool) -> Option<FieldCommand> {
        parse_field_command(text, "Hermes", has_typed, can_rewrite)
    }
    fn rewrite(request: &str, whole: bool) -> Option<FieldCommand> {
        Some(FieldCommand::Rewrite { request: request.into(), whole })
    }

    #[test]
    fn type_that_types_the_last_reply_as_it_is() {
        for said in [
            "Type that.",
            "type it",
            "Paste that in.",
            "Type that out for me, please.",
            "Okay, type that into the field",
            "Hermes, type your answer",
            "paste the answer here",
            "Write that down.",
            "Put that in the text box",
            "Can you type what you said?",
            "type Hermes's answer",
            "Type what Hermes said.",
            "insert that",
        ] {
            assert_eq!(parse(said, false, true), Some(FieldCommand::TypeLast), "{said}");
        }
    }

    #[test]
    fn type_with_more_asks_the_agent_for_the_text() {
        for said in [
            "Type a shorter version.",
            "type just the engine names",
            "Paste a summary of that in here",
            "Hermes, type it as a bulleted list",
            "could you type that in Spanish",
            "to type a shorter version",
            "Put a one-line version in the field",
        ] {
            assert_eq!(parse(said, false, true), Some(FieldCommand::Type { request: said.trim().into() }), "{said}");
        }
    }

    #[test]
    fn ordinary_messages_are_not_field_commands() {
        for said in [
            "What time is it?",
            "How far is Dallas from Huntsville?",
            "Typescript or JavaScript for this?",
            "Change the thermostat to seventy",
            "make a reminder for Tuesday",
            "type",
            "Write a poem about cats",
            "put the kettle on",
        ] {
            assert_eq!(parse(said, true, true), None, "{said}");
        }
    }

    #[test]
    fn rewrites_need_something_to_rewrite() {
        // Before the agent has typed anything, only a request that names the text counts.
        assert_eq!(parse("Make it shorter", false, true), None);
        assert_eq!(parse("shorten it", false, true), None);
        assert_eq!(
            parse("Rewrite my text to sound more formal", false, true),
            rewrite("Rewrite my text to sound more formal", true)
        );
        assert_eq!(parse("fix the spelling", false, true), rewrite("fix the spelling", true));

        // After it has, "it" and "that" are what it typed.
        assert_eq!(parse("Make it shorter", true, true), rewrite("Make it shorter", false));
        assert_eq!(parse("shorten that", true, true), rewrite("shorten that", false));
        assert_eq!(parse("Rephrase", true, true), rewrite("Rephrase", false));
        assert_eq!(
            parse("change Tuesday to Wednesday in it", true, true),
            rewrite("change Tuesday to Wednesday in it", false)
        );
        assert_eq!(
            parse("Rewrite the whole thing as a question", true, true),
            rewrite("Rewrite the whole thing as a question", true)
        );
        assert_eq!(
            parse("Hermes, clean up everything I wrote", true, true),
            rewrite("Hermes, clean up everything I wrote", true)
        );
    }

    #[test]
    fn without_access_to_the_field_nothing_is_a_rewrite() {
        assert_eq!(parse("Rewrite my text to sound more formal", false, false), None);
        assert_eq!(parse("Make it shorter", true, false), None);
        assert_eq!(parse("type that", false, false), Some(FieldCommand::TypeLast));
    }

    #[test]
    fn after_the_wake_phrase_only_type_that_counts() {
        let hermes = WakeWords::named("Hermes");
        let after = |said: &str| parse_field_command_after_wake_word(said, &hermes);
        assert_eq!(after("Vox Control, type that."), Some(FieldCommand::TypeLast));
        assert_eq!(after("Vox Control, paste Hermes's answer"), Some(FieldCommand::TypeLast));
        assert_eq!(after("Hey Hermes, type that"), Some(FieldCommand::TypeLast));
        assert_eq!(after("Vox Control, type a shorter version"), None);
        assert_eq!(after("type that"), None);
        assert_eq!(after("Vox Control, notes buy milk"), None);
        let vox = WakeWords::default();
        assert_eq!(parse_field_command_after_wake_word("Hey Vox, type that.", &vox), Some(FieldCommand::TypeLast));
    }
}
