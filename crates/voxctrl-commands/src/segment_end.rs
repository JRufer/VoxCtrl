//! Hands-free mode: when a lone "send" ends a part of a recording.
//!
//! While a tap or toggle recording keeps running, saying "send" on its own
//! after a finished thought delivers what was said so far. The audio side
//! (`voxctrl-segments`) finds a short island of speech between two pauses and
//! the app transcribes just that island on the device. These are the text
//! rules that follow, gates 2 to 6 of docs/voice-commands.md "Hands-free
//! mode":
//!
//! 2. the island's transcript is exactly an end phrase ([`EndPhrases::is_island`]);
//! 3. at least one word comes before it;
//! 4. the word before it does not leave the sentence hanging ("I'll", "to",
//!    "please", "did you", "let me"), and the sentence is not a condition
//!    ("when you're ready, send");
//! 5. it is not being talked about ("the button that says send", "hit send");
//! 6. the part's own full transcript ends with the phrase and gates 3 to 5
//!    hold on it ([`end_part`]).
//!
//! A false send types half a sentence into someone's chat; a missed one costs
//! nothing, because the words are delivered with the next "send" or when the
//! recording stops. Every rule here leans towards missing. The word lists
//! live in `agent.rs`, beside the agent's own use of "send".

use crate::agent::{BARE_VERB_CAUSERS, DANGLING_WORDS, QUESTION_AUXILIARIES, QUOTING_WORDS, YOU_ENDERS};
use crate::text::{bare, fold_case, words_with_offsets};

/// The end phrase when the user has not chosen any.
pub const DEFAULT_END_PHRASE: &str = "send";

/// How many words before the end phrase a quoting word is looked for in.
const QUOTING_WINDOW: usize = 4;

/// Opening words of a sentence that make it a condition or a time, so a
/// "send" ending it is an instruction to someone else: "when you're ready,
/// send", "if it looks good send", "once it's signed, send".
const CONDITION_OPENERS: &str = "\
    if when whenever once unless until till after before as while since because though although whether";

/// Object pronouns that become the subject of a bare "send" after
/// [`BARE_VERB_CAUSERS`]: "let me send", "make them send".
const OBJECT_PRONOUNS: &str = "\
    me us him her them it";

/// Words that, after a question auxiliary, are the subject of the "send":
/// "did it send", "should this send", "will that send", "can you send".
const QUESTION_SUBJECTS: &str = "\
    it this that you there these those everything something";

/// Words that open a noun phrase: "can the server send".
const DETERMINERS: &str = "\
    the a an my your his her our their its this that these those every";

/// Adverbs of time that end a thought ("see you later", "leaving now") but
/// hang after a subject or a modal ("I'll now send", "we'll soon send").
const TIME_ADVERBS: &str = "\
    now later soon today tomorrow tonight first next again better rather best sooner";

/// Subjects and modals a [`TIME_ADVERBS`] word hangs after.
const SUBJECTS_AND_MODALS: &str = "\
    i we they he she it i'll we'll they'll he'll she'll it'll you'll i'd we'd they'd you'd will would can could \
    should shall may might must to won't can't don't didn't please and then just also had not";

/// Adjectives that make "send" a noun after a determiner: "the big send",
/// "a quick send", "your final send".
const SEND_ADJECTIVES: &str = "\
    big quick final last first next mass bulk blue green red grey gray little second third test scheduled \
    delayed late early actual real fast slow same other one god";

/// Short replies that, alone and unpunctuated before "send", are more likely
/// a reply about sending ("yes send", "ok send") than a finished message.
const BARE_REPLIES: &str = "\
    yes yeah yep no nope ok okay sure fine alright right good great";

/// How recognisers and people write some short words.
fn normal(word: String) -> String {
    match word.as_str() {
        "u" | "ya" | "yu" => "you".to_string(),
        "ur" => "your".to_string(),
        "pls" | "plz" | "pleas" => "please".to_string(),
        "r" => "are".to_string(),
        "n" => "and".to_string(),
        "cuz" | "coz" | "cos" => "because".to_string(),
        _ => word,
    }
}

/// Words that take "that" as their object, so "that" ends the thought: "I
/// agree with that", "do that", "love that".
const THAT_ENDERS: &str = "\
    with about for of to like on at from in into by than after before do did does done doing love loved hate \
    hated see saw seen know knew heard read try tried need want got get fix fixed change changed check checked \
    remember forget forgot mean meant take took use used all just exactly liked agree approve approved sign \
    signed send sent";

/// Characters that end a sentence in a transcript.
fn ends_sentence(word: &str) -> bool {
    word.trim_end_matches(['"', '\'', ')', '\u{201d}', '\u{2019}']).ends_with(['.', '?', '!'])
}

/// One word of a transcript: where it starts, as written, and folded and bare.
#[derive(Debug)]
struct Word<'a> {
    at: usize,
    raw: &'a str,
    bare: String,
}

/// The words of `text` that have letters or digits, with straight apostrophes.
fn words(text: &str) -> Vec<Word<'_>> {
    words_with_offsets(text)
        .into_iter()
        .map(|(at, raw)| Word { at, raw, bare: normal(bare(&fold_case(raw)).replace(['\u{2019}', '\u{2018}'], "'")) })
        .filter(|w| !w.bare.is_empty())
        .collect()
}

/// `word` is one of the space-separated words of `list`.
fn is_in(word: &str, list: &str) -> bool {
    list.split_whitespace().any(|w| w == word)
}

/// The phrases that end a part. Each is one or two plain words; matching is
/// on whole words, case and punctuation aside, with no fuzzy matching: "sent",
/// "sand", "spend" and "cent" are real words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndPhrases {
    phrases: Vec<Vec<String>>,
}

impl Default for EndPhrases {
    fn default() -> Self {
        EndPhrases { phrases: vec![vec![DEFAULT_END_PHRASE.to_string()]] }
    }
}

impl EndPhrases {
    /// The valid phrases among `phrases` ([`EndPhrases::check`]); the default
    /// ("send") when none is valid.
    pub fn new(phrases: &[&str]) -> Self {
        let phrases: Vec<Vec<String>> = phrases
            .iter()
            .filter(|p| Self::check(p).is_ok())
            .map(|p| words(p).into_iter().map(|w| w.bare).collect::<Vec<_>>())
            .collect();
        if phrases.is_empty() {
            return Self::default();
        }
        let mut unique: Vec<Vec<String>> = Vec::new();
        for p in phrases {
            if !unique.contains(&p) {
                unique.push(p);
            }
        }
        // Longest first, so a two-word phrase is matched before a one-word
        // phrase that ends it.
        unique.sort_by_key(|p| std::cmp::Reverse(p.len()));
        EndPhrases { phrases: unique }
    }

    /// Why `phrase` can't be an end phrase, for Settings: it must be one or
    /// two words of letters, and none of them a word that can't end a
    /// finished thought or that talks about a word.
    pub fn check(phrase: &str) -> Result<(), &'static str> {
        let ws = words(phrase);
        if ws.is_empty() {
            return Err("an end phrase needs a word");
        }
        if ws.len() > 2 {
            return Err("an end phrase is one or two words");
        }
        if phrase.chars().any(|c| !(c.is_alphabetic() || c.is_whitespace() || c == '\'' || c == '\u{2019}')) {
            return Err("an end phrase is letters only");
        }
        if ws.iter().any(|w| w.bare.chars().count() < 2) {
            return Err("each word of an end phrase needs two letters or more");
        }
        let joined: Vec<&str> = ws.iter().map(|w| w.bare.as_str()).collect();
        if joined != [DEFAULT_END_PHRASE]
            && ws.iter().any(|w| is_in(&w.bare, DANGLING_WORDS) || is_in(&w.bare, QUOTING_WORDS))
        {
            return Err("that word is too common in ordinary speech");
        }
        Ok(())
    }

    /// The phrases, as their words joined by a space.
    pub fn phrases(&self) -> Vec<String> {
        self.phrases.iter().map(|p| p.join(" ")).collect()
    }

    /// Gate 2: the island's transcript is exactly one of the phrases.
    pub fn is_island(&self, island_text: &str) -> bool {
        let said: Vec<String> = words(island_text).into_iter().map(|w| w.bare).collect();
        !said.is_empty() && self.phrases.contains(&said)
    }

    /// The length in words of the phrase `ws` ends with, if any.
    fn ending(&self, ws: &[Word<'_>]) -> Option<usize> {
        self.phrases
            .iter()
            .find(|p| ws.len() >= p.len() && ws[ws.len() - p.len()..].iter().zip(p.iter()).all(|(w, p)| w.bare == *p))
            .map(Vec::len)
    }
}

/// What a part's final transcript means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartEnd {
    /// Gates 3 to 6 hold: deliver `text`, the carried text and this part with
    /// the end phrase taken off and the punctuation that joined it tidied.
    Send { text: String },
    /// Not a send: keep `carry` (the carried text and this part, end phrase
    /// and all) and put it before the next part's transcript.
    Carry { carry: String },
}

/// Join carried text and a part's transcript the way dictation joins them.
pub fn join_parts(carried: &str, transcript: &str) -> String {
    match (carried.trim(), transcript.trim()) {
        ("", t) => t.to_string(),
        (c, "") => c.to_string(),
        (c, t) => format!("{c} {t}"),
    }
}

/// Gate 6, and gates 3 to 5 again, on the part's final transcript after the
/// text carried from earlier parts. When the island said "send" but the
/// whole sentence shows it wasn't the command ("Tell him I'll… send"), the
/// answer is [`PartEnd::Carry`].
pub fn end_part(carried: &str, transcript: &str, phrases: &EndPhrases) -> PartEnd {
    let full = join_parts(carried, transcript);
    let carry = || PartEnd::Carry { carry: full.clone() };
    if transcript.trim().is_empty() {
        return carry();
    }
    let ws = words(&full);
    let Some(len) = phrases.ending(&ws) else {
        return carry();
    };
    // Only the end phrase, with nothing carried: a "send" said again after
    // one that already went (or with nothing to send). It is the command,
    // never text, and there is nothing to deliver.
    if ws.len() == len {
        return PartEnd::Carry { carry: String::new() };
    }
    let (before, said) = ws.split_at(ws.len() - len);
    // The end phrase came from this part, not from text already carried.
    if said[0].at < full.len() - transcript.trim().len() {
        return carry();
    }
    // Quotation marks around the phrase: it's being written, not said.
    if said.iter().any(|w| w.raw.contains(['"', '\u{201c}', '\u{201d}', '\'', '\u{2018}', '\u{2019}', '*', '`'])) {
        return carry();
    }
    let text_before = &full[..said[0].at];
    // "That" reads as a thought left open; after "scratch" it is the command.
    let command = carried.trim().is_empty() && crate::is_scratch_that(text_before);
    if !command && !finished(text_before, before) {
        return carry();
    }
    PartEnd::Send { text: tidy(text_before) }
}

/// Gates 3 to 5 on their own: `text_before` is a finished thought that a
/// lone "send" after it can end. For tests and for an early hint.
pub fn finished_before_end(text_before: &str) -> bool {
    finished(text_before, &words(text_before))
}

fn finished(text_before: &str, before: &[Word<'_>]) -> bool {
    // Gate 3: something to send.
    if before.is_empty() {
        return false;
    }
    // A hesitation or an introduction just before the phrase: "I'll… send",
    // "it says: send", "if you can, send", "the – send".
    let joint = text_before.trim_end();
    if joint.ends_with(['…', ':', ',', ';', '-', '\u{2013}', '\u{2014}', '(', '"', '\u{201c}', '/', '&', '+'])
        || joint.ends_with("..")
    {
        return false;
    }
    // An unclosed quotation: the phrase is inside it.
    let quotes = joint.chars().filter(|c| *c == '"').count();
    let opened = joint.chars().filter(|c| *c == '\u{201c}').count();
    let closed = joint.chars().filter(|c| *c == '\u{201d}').count();
    if quotes % 2 == 1 || opened > closed {
        return false;
    }
    // Gate 4: the word before leaves nothing hanging.
    if !leaves_nothing_hanging(before) {
        return false;
    }
    // Gate 4: the sentence the phrase ends, or the one just before it when
    // the phrase stands alone, is not a condition: "when you're ready, send",
    // "If it looks good. Send."
    let n = before.len();
    let sentence_start = before[..n - 1].iter().rposition(|w| ends_sentence(w.raw)).map_or(0, |i| i + 1);
    let sentence = &before[sentence_start..];
    if sentence.iter().take(2).any(|w| is_in(&w.bare, CONDITION_OPENERS)) {
        return false;
    }
    // Gate 5: not talking about the word. Only the sentence "send" is in
    // counts: in "Write to my notes. Send." the "write" is the request's,
    // and the full stop already ended it.
    let own_sentence = before.iter().rposition(|w| ends_sentence(w.raw)).map_or(0, |i| i + 1);
    let window = &before[before.len().saturating_sub(QUOTING_WINDOW).max(own_sentence)..];
    if window.iter().any(|w| is_in(&w.bare, QUOTING_WORDS)) {
        return false;
    }
    true
}

/// Gate 4 on the last word or two before the phrase.
fn leaves_nothing_hanging(before: &[Word<'_>]) -> bool {
    let n = before.len();
    let last = &before[n - 1];
    let prev = n.checked_sub(2).map(|i| &before[i]);
    // "send" said just after a sentence ended in the previous word's
    // punctuation can't hang on it.
    let prev_in_sentence = prev.filter(|p| !ends_sentence(p.raw));
    let word = last.bare.as_str();
    if is_in(word, DANGLING_WORDS) {
        return false;
    }
    if word == "you" {
        // "thank you", "see you", "for you" end a thought; "did you", "can
        // you", "you" alone, "when you" don't.
        return prev_in_sentence.is_some_and(|p| is_in(&p.bare, YOU_ENDERS) && !is_in(&p.bare, QUESTION_AUXILIARIES));
    }
    if is_in(word, OBJECT_PRONOUNS) && prev_in_sentence.is_some_and(|p| is_in(&p.bare, BARE_VERB_CAUSERS)) {
        return false;
    }
    // "the ones that send", "the email which send…": a relative "that"
    // after anything but a word that takes it as an object.
    if word == "that" && !prev_in_sentence.is_some_and(|p| is_in(&p.bare, THAT_ENDERS)) {
        return false;
    }
    let unpunctuated = !ends_sentence(last.raw);
    // "now send", "all right, now send": unless a sentence ends with it
    // ("Leaving now!"), "now" leads into the "send".
    if is_in(word, TIME_ADVERBS) && (n == 1 || (word == "now" && unpunctuated)) {
        return false;
    }
    // "yes send", "ok send".
    if n == 1 && unpunctuated && is_in(word, BARE_REPLIES) {
        return false;
    }
    // "Hey Carl send": a greeting or wake phrase with nothing after it.
    let sentence_start = before[..n - 1].iter().rposition(|w| ends_sentence(w.raw)).map_or(0, |i| i + 1);
    let sentence = &before[sentence_start..];
    if unpunctuated && sentence.len() <= 3 && is_in(&sentence[0].bare, "hey hi hello yo ok okay") {
        return false;
    }
    if let Some(p) = prev_in_sentence {
        let named = last.raw.chars().next().is_some_and(char::is_uppercase);
        // "have Bob send", "let Sarah send".
        if named && is_in(&p.bare, BARE_VERB_CAUSERS) {
            return false;
        }
        if is_in(word, TIME_ADVERBS) && is_in(&p.bare, SUBJECTS_AND_MODALS) {
            return false;
        }
        if is_in(word, SEND_ADJECTIVES) && is_in(&p.bare, DETERMINERS) {
            return false;
        }
        // "we might as well send".
        if word == "well" && p.bare == "as" {
            return false;
        }
        // "did it send", "will Sarah send". Not after "do": "do it" is an
        // order, and "do it send" isn't English.
        if is_in(&p.bare, QUESTION_AUXILIARIES)
            && !is_in(&p.bare, "do don't")
            && (is_in(word, QUESTION_SUBJECTS) || is_in(word, OBJECT_PRONOUNS) || named)
        {
            return false;
        }
        // "can the server send", "did my email send": an auxiliary, then a
        // determiner, then the subject.
        if n >= 3 && is_in(&p.bare, DETERMINERS) {
            let before_prev = &before[n - 3];
            let asks = is_in(&before_prev.bare, QUESTION_AUXILIARIES) && !is_in(&before_prev.bare, "do don't");
            if (asks || is_in(&before_prev.bare, BARE_VERB_CAUSERS)) && !ends_sentence(before_prev.raw) {
                return false;
            }
        }
    }
    true
}

/// `text` without the space and joining punctuation before a removed end phrase.
fn tidy(text: &str) -> String {
    text.trim_end().trim_end_matches([',', ';', ':', '-', '\u{2013}', '\u{2014}']).trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send() -> EndPhrases {
        EndPhrases::default()
    }

    fn sends(text: &str) -> Option<String> {
        match end_part("", text, &send()) {
            PartEnd::Send { text } => Some(text),
            PartEnd::Carry { .. } => None,
        }
    }

    #[test]
    fn island_is_exactly_the_phrase() {
        let p = send();
        for yes in ["send", "Send.", " SEND! ", "send?", "\"Send\""] {
            assert!(p.is_island(yes), "{yes}");
        }
        for no in [
            "",
            "sent",
            "sand",
            "spend",
            "cent",
            "Send it.",
            "and send",
            "send send",
            "Sending.",
            "resend",
            "re-send",
            "Thank you.",
        ] {
            assert!(!p.is_island(no), "{no}");
        }
    }

    #[test]
    fn phrases_are_checked() {
        assert_eq!(EndPhrases::new(&[]).phrases(), ["send"]);
        assert_eq!(EndPhrases::new(&["", "to", "send it now please"]).phrases(), ["send"]);
        assert_eq!(EndPhrases::new(&["Over", "send", "over and out"]).phrases(), ["over", "send"]);
        assert_eq!(EndPhrases::new(&["roger that", "send"]).phrases(), ["roger that", "send"]);
        assert!(EndPhrases::check("send").is_ok());
        assert!(EndPhrases::check("over").is_ok());
        assert!(EndPhrases::check("the").is_err());
        assert!(EndPhrases::check("press").is_err());
        assert!(EndPhrases::check("send 2").is_err());
        assert!(EndPhrases::check("a b").is_err());
    }

    #[test]
    fn send_takes_the_phrase_off() {
        assert_eq!(sends("Book the table for eight. Send.").as_deref(), Some("Book the table for eight."));
        assert_eq!(sends("Hey Carl, what's the weather? Send").as_deref(), Some("Hey Carl, what's the weather?"));
        assert_eq!(sends("on my way. send").as_deref(), Some("on my way."));
    }

    #[test]
    fn carried_text_joins_and_counts() {
        let p = send();
        assert_eq!(
            end_part("Running late.", "Be there at six. Send.", &p),
            PartEnd::Send { text: "Running late. Be there at six.".into() }
        );
        // "I'll" was carried: the whole sentence hangs.
        assert_eq!(end_part("Tell him I'll", "send", &p), PartEnd::Carry { carry: "Tell him I'll send".into() });
        // The phrase must come from this part.
        assert!(matches!(end_part("Done. Send.", "", &p), PartEnd::Carry { .. }));
        // Nothing before it.
        assert!(matches!(end_part("", "Send.", &p), PartEnd::Carry { .. }));
    }

    #[test]
    fn two_word_phrases() {
        let p = EndPhrases::new(&["over and"]);
        assert_eq!(p.phrases(), ["send"], "'and' is a dangling word");
        let p = EndPhrases::new(&["roger that"]);
        assert_eq!(end_part("", "See you at six. Roger that.", &p), PartEnd::Send { text: "See you at six.".into() });
        assert!(matches!(end_part("", "See you at six. Send.", &p), PartEnd::Carry { .. }));
    }

    #[test]
    fn hanging_words() {
        for text in [
            "I'll send",
            "I\u{2019}ll send",
            "please send",
            "did you send",
            "can you send",
            "thank you, send",
            "let me send",
            "did it send",
            "will Sarah send",
            "can the server send",
            "when you're ready send",
            "If it looks good. Send", // a condition, then "send" alone
        ] {
            assert_eq!(sends(text), None, "{text}");
        }
        for text in ["Thank you. Send", "Just do it. Send.", "Meet at 6. Send", "Call me. Send."] {
            assert!(sends(text).is_some(), "{text}");
        }
    }

    #[test]
    fn finished_before_end_alone() {
        assert!(finished_before_end("Thank you."));
        assert!(finished_before_end("See you at eight"));
        assert!(!finished_before_end("Did you"));
        assert!(!finished_before_end(""));
        assert!(!finished_before_end("the button says"));
    }

    #[test]
    fn a_repeated_send_with_nothing_carried_is_dropped() {
        let p = EndPhrases::default();
        // Said again after a part already went: nothing to type, no "send" left over.
        assert_eq!(end_part("", "Scratch that. Send.", &p), PartEnd::Send { text: "Scratch that.".into() });
        assert_eq!(end_part("", "scratch that send", &p), PartEnd::Send { text: "scratch that".into() });
        assert_eq!(end_part("", "send.", &p), PartEnd::Carry { carry: String::new() });
        assert_eq!(end_part("", "Send", &p), PartEnd::Carry { carry: String::new() });
        // After carried text it stays carried, as before ("Tell him I'll || send").
        assert_eq!(end_part("Tell him I'll", "send", &p), PartEnd::Carry { carry: "Tell him I'll send".into() });
    }
}
