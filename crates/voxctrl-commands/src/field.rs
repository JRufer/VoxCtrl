//! Requests to put the agent's words into the text field instead of speaking
//! them: "type that", "type a shorter version", "make it more formal".
//!
//! These are parsed only from what is already going to the agent (the reply
//! window, agent mode on the phone, or the payload of "Hey Carl, …"), plus a
//! few exact phrases right after the wake phrase ("Hey Carl, type that").

use crate::text::{bare, fold_case, trim_opening, words_with_offsets};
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
    /// "Write …": type the rest at the cursor exactly as it was said, like a
    /// dictation. Nothing is sent to the agent.
    Write { text: String },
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
        // "Write that" alone is the last reply; "write that I'm late" is dictation ([`write_text`]).
        "write" => true,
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
    if let Some(text) = write_text(text, &name) {
        return Some(FieldCommand::Write { text });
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

/// Phrases that point at the text the person has selected, or at how text is written.
const SELECTED_TEXT: &[&str] = &[
    "the selection",
    "my selection",
    "selected text",
    "highlighted text",
    "this text",
    "this sentence",
    "these sentences",
    "this paragraph",
    "these paragraphs",
    "this message",
    "this email",
    "this part",
    "commas",
    "capitals",
    "capital letters",
    "typo",
    "typos",
];
/// Things an agent does with a selection other than changing it.
const NOT_AN_EDIT: &[&str] = &[
    "reminder",
    "reminders",
    "calendar",
    "event",
    "appointment",
    "alarm",
    "timer",
    "task",
    "tasks",
    "todo",
    "to-do",
    "todos",
    "to-dos",
    "note",
    "notes",
    "journal",
    "memory",
    "skill",
    "clipboard",
    "aloud",
    "your",
];

/// Whether what follows "make sure" says how the text should be: "this email is
/// polite", "that the text has no typos". Not what should happen with it: "you
/// reply to this email", "this email is sent today".
fn sure_how_it_reads(w: &[String]) -> bool {
    const HOW: &[&str] =
        &["is", "are", "isn't", "aren't", "sounds", "sound", "reads", "read", "has", "have", "doesn't", "don't"];
    const DONE_WITH_IT: &[&str] = &[
        "sent",
        "delivered",
        "saved",
        "deleted",
        "archived",
        "read",
        "answered",
        "forwarded",
        "copied",
        "cc'd",
        "shared",
        "emailed",
        "mailed",
        "submitted",
        "uploaded",
        "published",
        "moved",
        "filed",
        "backed",
        "attached",
        "pinned",
        "flagged",
        "inbox",
        "outbox",
        "drafts",
        "folder",
        "spam",
        "trash",
        "send",
        "arrive",
        "scheduled",
        "marked",
        "printed",
        "posted",
        "get",
        "go",
    ];
    let w = if w.first().is_some_and(|t| t == "that") { &w[1..] } else { w };
    let Some(verb) = w.iter().position(|t| is_in(t, HOW)) else { return false };
    let starts_with_text = matches!(w[0].as_str(), "this" | "these" | "the" | "my" | "it" | "there");
    starts_with_text && (1..=3).contains(&verb) && !w[verb + 1..].iter().any(|t| is_in(t, DONE_WITH_IT))
}

/// Whether `text`, already for the agent, asks to change the text the person
/// has selected: "make this shorter", "fix the grammar", "translate this to
/// Spanish". Only plain cases: anything else goes to the agent, which can ask
/// for the selection itself.
pub fn is_selection_edit(text: &str, agent_name: &str) -> bool {
    let all = words(text);
    let name = words(agent_name);
    let w = core(&all, &name);
    let Some(verb) = w.first().map(String::as_str) else { return false };
    if w.iter().any(|t| is_in(t, NOT_AN_EDIT)) {
        return false;
    }
    let joined = w.join(" ");
    let about_text = has(&joined, WHOLE_FIELD) || has(&joined, TEXT_WORDS) || has(&joined, SELECTED_TEXT);
    let next = w.get(1).map(String::as_str).unwrap_or_default();
    let points = |t: &str| matches!(t, "this" | "these" | "that" | "it");
    let this = points(next);
    match verb {
        v if is_in(v, TEXT_ONLY_VERBS) => true,
        // "Make a summary of this email" and "make me a list" ask for new text,
        // "make a shorter version of this email" for this text changed.
        "make" => {
            let new_text = matches!(next, "a" | "an" | "me" | "some") && !w.iter().any(|t| t == "version");
            if next == "sure" {
                return about_text && sure_how_it_reads(&w[2..]);
            }
            this || (about_text && !new_text)
        }
        "turn" | "convert" => (this || about_text) && w[1..].iter().any(|t| t == "into"),
        "translate" => this || about_text || matches!(next, "to" | "into"),
        // "Clean up", "clean up this": not "clean up my desk".
        "clean" | "tidy" => {
            let what = if next == "up" { &w[2..] } else { &w[1..] };
            this || about_text || what.first().is_none_or(|t| points(t))
        }
        "fix" | "correct" | "edit" | "trim" | "expand" => w.len() == 1 || this || about_text,
        // "Change that to seven" and "change it to Friday" are mostly about what
        // the agent just said. When they are not, it asks for the selection.
        "change" => about_text || matches!(next, "this" | "these"),
        "add" | "remove" => has(&joined, &["punctuation", "commas", "capitals", "capital letters", "typos"]),
        _ => false,
    }
}

/// "Write hello world": the words after "write", as they were said, with a
/// capital to start them as a dictation would have. Only fillers, "can you"
/// and the agent's name may come before "write". `None` when the text does
/// not start that way or nothing follows "write".
fn write_text(text: &str, name: &[String]) -> Option<String> {
    let folded = fold_case(text);
    let spans = words_with_offsets(&folded);
    let w: Vec<String> = spans.iter().map(|(_, s)| bare(s).replace('’', "'")).collect();
    let mut at = 0;
    while at < w.len() {
        if w[at].is_empty() || is_in(&w[at], FILLERS) {
            at += 1;
        } else if is_in(&w[at], MODALS) && w.get(at + 1).is_some_and(|n| n == "you") {
            at += 2;
        } else if !name.is_empty() && at + name.len() <= w.len() && w[at..at + name.len()] == *name {
            at += name.len();
        } else {
            break;
        }
    }
    if w.get(at).map(String::as_str) != Some("write") {
        return None;
    }
    // "Write: …" and "write, …" lose the punctuation that joined them.
    let (offset, word) = spans[at];
    let rest = trim_opening(&text[offset + word.len()..]);
    let mut chars = rest.chars();
    let first = chars.next()?;
    Some(first.to_uppercase().chain(chars).collect())
}

/// "Hey Carl, type that" and "Hey Carl, write …": only the type-it-as-it-is
/// phrases and exact dictation, right after the wake phrase.
pub fn parse_field_command_after_wake_word(text: &str, wake: &WakeWords) -> Option<FieldCommand> {
    let after = after_wake_word(text, wake)?.rest;
    let all = words(after);
    let name = wake.name_words();
    if is_type_last(core(&all, name), name) {
        return Some(FieldCommand::TypeLast);
    }
    write_text(after, name).map(|text| FieldCommand::Write { text })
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
            "put the kettle on",
        ] {
            assert_eq!(parse(said, true, true), None, "{said}");
        }
    }

    #[test]
    fn write_types_the_rest_exactly() {
        let write = |text: &str| Some(FieldCommand::Write { text: text.into() });
        assert_eq!(parse("Write I'll be there at five.", false, true), write("I'll be there at five."));
        assert_eq!(parse("write: see you soon", false, true), write("See you soon"));
        assert_eq!(parse("Okay, write, Thanks for the update!", false, true), write("Thanks for the update!"));
        assert_eq!(
            parse("Hermes, write the meeting moved to Friday.", false, true),
            write("The meeting moved to Friday.")
        );
        assert_eq!(parse("Can you write a poem about cats", false, true), write("A poem about cats"));
        assert_eq!(parse("Write Sam a reply saying I'm late", false, true), write("Sam a reply saying I'm late"));
        assert_eq!(parse("Write that I'm running late", false, true), write("That I'm running late"));
        // Nothing after it, or the last reply: not dictation.
        assert_eq!(parse("Write.", false, true), None);
        assert_eq!(parse("write that", false, true), Some(FieldCommand::TypeLast));
        assert_eq!(parse("Write that down.", false, true), Some(FieldCommand::TypeLast));
        // "Write" later in the sentence is a message.
        assert_eq!(parse("How do I write a cover letter?", false, true), None);
        assert_eq!(parse("Rewrite it shorter", false, false), None);
        assert_eq!(parse("Writer's block is real", false, true), None);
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
    fn an_edit_of_the_selection_is_told_from_other_requests() {
        for said in [
            "Make this shorter.",
            "Hermes, make it more polite, please",
            "Can you shorten this?",
            "Shorten.",
            "Rewrite this as a formal email",
            "Fix the spelling and grammar",
            "Clean this up",
            "clean up",
            "Clean up this paragraph",
            "Tidy up the wording",
            "Make my email more formal",
            "Make a shorter version of this email",
            "Make sure this email is polite",
            "Make sure this email is in French",
            "Make sure that the text has no typos",
            "Make sure there are no typos",
            "Translate this to Spanish",
            "Translate to French",
            "Turn this into bullet points",
            "Change this to the past tense",
            "Add punctuation",
            "Fix this",
            "Capitalize the selection",
        ] {
            assert!(is_selection_edit(said, "Hermes"), "{said}");
        }
        for said in [
            "What does this mean?",
            "Summarize this",
            "Read this aloud",
            "Add this to my shopping list",
            "Remove that from my calendar",
            "Turn this into a reminder for Tuesday",
            "Make this a to-do",
            "Turn it off",
            "Change the thermostat to seventy",
            "Change it to three o'clock",
            "Translate good morning to French",
            "Shorten your answer",
            "make a reminder for Tuesday",
            "Make lunch plans",
            "Clean up my desk",
            "Tidy up the living room",
            "Clean the kitchen",
            "Make a summary of this email",
            "Make me a list from the text",
            "Make sure you reply to this email",
            "Make sure this email is sent today",
            "Make sure this email is copied to Bob",
            "Make sure this file is backed up",
            "Make sure this email is in my inbox",
            "Make sure Bob is copied on this email",
            "Change that to seventy degrees",
            "Delete that",
            "",
        ] {
            assert!(!is_selection_edit(said, "Hermes"), "{said}");
        }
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
        assert_eq!(
            after("Hey Hermes, write lunch is at noon."),
            Some(FieldCommand::Write { text: "Lunch is at noon.".into() })
        );
        assert_eq!(after("write lunch is at noon"), None);
        assert_eq!(after("type that"), None);
        assert_eq!(after("Vox Control, notes buy milk"), None);
        let vox = WakeWords::default();
        assert_eq!(parse_field_command_after_wake_word("Hey Vox, type that.", &vox), Some(FieldCommand::TypeLast));
    }
}
