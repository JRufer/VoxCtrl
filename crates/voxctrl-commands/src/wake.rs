//! The wake phrase: what a dictation must open with to be a command rather
//! than text to type.
//!
//! "Vox Control" (and "VoxCtrl") always works. The other phrase is "Hey"
//! and the agent's name: "Hey Carl" when the agent is called Carl, "Hey Vox"
//! when it has no name. Speech recognition has no wake-word model behind it
//! here: the whole dictation is transcribed and these functions look for the
//! phrase in the text, including the ways engines commonly mishear it.

use crate::text::{bare, fold_case, is_boundary, levenshtein_distance, words_with_offsets};

/// The agent's name when none is set, and so the "Hey Vox" wake phrase.
pub const DEFAULT_NAME: &str = "Vox";

/// What VoxCtrl used to fill in when no name was set. A saved "Hermes" from
/// before is migrated to no name (see the desktop app's config migration).
pub const LEGACY_DEFAULT_NAME: &str = "Hermes";

/// How many words a wake phrase may start after. Engines that write fluent
/// prose open with a lead-in ("Okay, …", "So …") where a terser one gives the
/// wake phrase first (#186).
pub(crate) const MAX_LEAD_IN_WORDS: usize = 3;

/// The words that make a name into a wake phrase: "Hey Carl", "Hi Carl",
/// "Okay Carl". A bare "Carl, …" is not one: it is too often the start of a
/// sentence about someone called Carl.
const GREETINGS: &[&str] = &["hey", "hay", "hei", "heya", "hi", "okay", "ok"];

/// What may come before "Hey Carl": a lead-in, never words of a sentence
/// ("I said hey Carl …").
const LEAD_INS: &[&str] =
    &["okay", "ok", "so", "um", "uh", "well", "oh", "alright", "right", "and", "yeah", "hey", "hi"];

/// The always-on phrases, matched anywhere in the text.
const VOX_CONTROL: &[&str] = &["voxctrl", "vox ctrl", "vox-ctrl", "vox control"];
/// "Hey Vox", matched anywhere in the text when the agent has no name.
const HEY_VOX: &[&str] = &["hey vox", "hey, vox", "hey-vox", "hey_vox"];

/// How speech recognition writes "Hermes", a common name for an agent.
const HERMES_MISHEARD: &[&str] =
    &["her mess", "her miss", "hermies", "hermis", "hermez", "hermès", "hermees", "herms", "hermy's"];

/// The wake phrases in force: built once from the agent's name and the other
/// spellings the user added for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WakeWords {
    /// The name as the user wrote it, or [`DEFAULT_NAME`].
    display: String,
    /// The name's folded words.
    name: Vec<String>,
    /// Every way of writing the name that counts as the name, the name first.
    variants: Vec<Vec<String>>,
}

impl Default for WakeWords {
    fn default() -> Self {
        Self::named("")
    }
}

impl WakeWords {
    /// The wake phrases for an agent called `agent_name`, with no other spellings.
    pub fn named(agent_name: &str) -> Self {
        Self::new::<&str>(agent_name, &[])
    }

    /// The wake phrases for an agent called `agent_name` (blank = no name, so
    /// "Hey Vox"), also heard as each of `also_heard_as`.
    pub fn new<S: AsRef<str>>(agent_name: &str, also_heard_as: &[S]) -> Self {
        let trimmed = agent_name.trim();
        let display = if trimmed.is_empty() { DEFAULT_NAME.to_string() } else { trimmed.to_string() };
        let name = name_words(&display);
        let mut variants = vec![name.clone()];
        if name == ["hermes"] {
            variants.extend(HERMES_MISHEARD.iter().map(|h| name_words(h)));
        }
        for heard in also_heard_as {
            let words = name_words(heard.as_ref());
            if !words.is_empty() && !variants.contains(&words) {
                variants.push(words);
            }
        }
        Self { display, name, variants }
    }

    /// The agent's name as it is said: the one set, or "Vox".
    pub fn name(&self) -> &str {
        &self.display
    }

    /// True when the agent has no name of its own, so the phrase is "Hey Vox".
    pub fn is_vox(&self) -> bool {
        self.name == ["vox"]
    }

    /// Where the agent's name starts in `words` at `at`: how many words it
    /// takes, or `None` when it is not there.
    pub(crate) fn name_at(&self, words: &[String], at: usize) -> Option<usize> {
        for variant in &self.variants {
            let end = at + variant.len();
            if variant.is_empty() || end > words.len() {
                continue;
            }
            let matches = if variant.len() == 1 {
                word_is_name(&words[at], &variant[0])
            } else {
                words[at..end].iter().zip(variant).all(|(w, v)| w == v)
            };
            if matches {
                return Some(variant.len());
            }
        }
        None
    }

    /// The name's folded words, for the text-field rules.
    pub(crate) fn name_words(&self) -> &[String] {
        &self.name
    }
}

fn name_words(name: &str) -> Vec<String> {
    fold_case(name).split_whitespace().map(bare).filter(|w| !w.is_empty()).collect()
}

/// One word of the name, allowing a possessive and, for names of five letters
/// or more, one wrong letter. Shorter names must match exactly: "Al" must not
/// match "all", nor "Carl" "car".
fn word_is_name(word: &str, name: &str) -> bool {
    let word = word.strip_suffix("'s").or_else(|| word.strip_suffix("’s")).unwrap_or(word);
    word == name || (name.chars().count() >= 5 && levenshtein_distance(word, name) <= 1)
}

/// True when `word` sounds like "vox" as speech recognition tends to mishear it
/// ("box", "fox", "walks", "locks"): short and ending in an x/ks sound.
pub(crate) fn sounds_like_vox(word: &str) -> bool {
    word.len() <= 6 && (word.ends_with('x') || word.ends_with("ks") || word.ends_with("cs"))
}

/// A dictation that opened with a wake phrase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Woken<'a> {
    /// Everything after the wake phrase, as said.
    pub rest: &'a str,
    /// The phrase was "Hey" and the agent's name ("Hey Carl"), so what
    /// follows is said to the agent unless it is another command.
    pub by_name: bool,
    /// Nothing but a lead-in ("okay, um, …") came before the phrase, so the
    /// dictation was addressed to the app. False for "I use VoxCtrl daily".
    pub opens: bool,
}

/// Where the first of `phrases` occurs in `folded` as whole words.
fn find_phrase(folded: &str, phrases: &[&str]) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    for phrase in phrases {
        let mut from = 0;
        while let Some(i) = folded[from..].find(phrase) {
            let at = from + i;
            let end = at + phrase.len();
            if is_boundary(folded[..at].chars().last()) && is_boundary(folded[end..].chars().next()) {
                if best.is_none_or(|(b, _)| at < b) {
                    best = Some((at, end));
                }
                break;
            }
            from = at + folded[at..].chars().next().map_or(1, char::len_utf8);
        }
    }
    best
}

/// What follows the wake phrase in `text`, or `None` when it has none and is
/// ordinary dictation.
pub fn after_wake_word<'a>(text: &'a str, wake: &WakeWords) -> Option<Woken<'a>> {
    let folded = fold_case(text);
    let words = words_with_offsets(&folded);
    let starts = words.len().min(MAX_LEAD_IN_WORDS + 1);
    let woken = |at: usize, end: usize, by_name: bool| {
        let opens = words
            .iter()
            .take_while(|(start, _)| *start < at)
            .map(|(_, w)| bare(w))
            .all(|w| w.is_empty() || LEAD_INS.contains(&w.as_str()));
        Woken { rest: &text[end..], by_name, opens }
    };

    // 1. The exact phrases, anywhere. "Hey <name>" is held to the opening
    //    words below: "I said hey Carl" is a sentence, not a command.
    let exact = find_phrase(&folded, VOX_CONTROL);
    let hey_vox = if wake.is_vox() { find_phrase(&folded, HEY_VOX) } else { None };
    let by_name = if wake.is_vox() { None } else { hey_name(&words, starts, wake) };
    let mut found: Option<(usize, usize, bool)> = None;
    for (candidate, named) in [(exact, false), (hey_vox, true), (by_name, true)] {
        if let Some((at, end)) = candidate {
            if found.is_none_or(|(f, _, _)| at < f) {
                found = Some((at, end, named));
            }
        }
    }
    if let Some((at, end, named)) = found {
        return Some(woken(at, end, named));
    }

    // Steps 2 and 3 recognise a *misheard* phrase, which cannot be searched
    // for anywhere without matching ordinary speech constantly. They are
    // anchored to the opening few words instead, where a wake phrase is.

    // 2. Misheard "vox control" ("box control", "walks control"): the first
    //    word must sound like "vox", so "take control" or "I lost control" is
    //    ordinary dictation.
    for skip in 0..starts {
        let Some([(first_at, first_w), (second_at, second_w)]) = words.get(skip..skip + 2) else {
            break;
        };
        let first = first_w.trim_matches(|c: char| c.is_ascii_punctuation());
        let second = second_w.trim_matches(|c: char| c.is_ascii_punctuation());
        if sounds_like_vox(first) && matches!(second, "control" | "ctrl" | "ctl" | "kontrol") {
            return Some(woken(*first_at, second_at + second_w.len(), false));
        }
    }

    // 3. One or two words close to the phrase ("hey box" for "hey vox" only
    //    when that is the phrase). Past the first word, demand a closer
    //    match: "I lost control" is three edits from "vox control".
    for skip in 0..starts {
        let (max_voxctrl, max_vox_control) = if skip == 0 { (2, 3) } else { (1, 1) };
        for len in (1..=2.min(words.len() - skip)).rev() {
            let span = &words[skip..skip + len];
            let tokens: Vec<&str> = span
                .iter()
                .map(|(_, w)| w.trim_matches(|c: char| c.is_ascii_punctuation()))
                .filter(|w| !w.is_empty())
                .collect();
            if tokens.is_empty() {
                continue;
            }
            let candidate = span.iter().map(|(_, w)| *w).collect::<Vec<_>>().join(" ");
            let candidate = candidate.trim_matches(|c: char| c.is_ascii_punctuation());
            let joined = tokens.join(" ");
            let close = levenshtein_distance(candidate, "voxctrl") <= max_voxctrl
                || levenshtein_distance(candidate, "vox control") <= max_vox_control;
            let hey_vox = wake.is_vox() && levenshtein_distance(&joined, "hey vox") <= 1;
            if close || hey_vox {
                let (last_at, last_w) = span[len - 1];
                return Some(woken(span[0].0, last_at + last_w.len(), hey_vox && !close));
            }
        }
    }
    None
}

/// What may be a command said to another name than the one in force ("Hey
/// Capri, …" where the agent is called Vox): the greeting with the name, and
/// what follows, for a name of one word and of two. Most of what opens this way
/// is a greeting to a person, so a caller has to see a command in the rest.
pub fn after_any_name(text: &str) -> impl Iterator<Item = (&str, &str)> {
    let folded = fold_case(text);
    let words = words_with_offsets(&folded);
    let greeted = words
        .iter()
        .take(MAX_LEAD_IN_WORDS + 1)
        .position(|(_, w)| GREETINGS.contains(&bare(w).as_str()))
        .filter(|i| words[..*i].iter().all(|(_, w)| LEAD_INS.contains(&bare(w).as_str())));
    let ends: Vec<(usize, usize)> = greeted
        .into_iter()
        .flat_map(|i| [i + 1, i + 2].map(|last| (i, last)))
        .filter_map(|(i, last)| {
            let (at, word) = words.get(last)?;
            Some((words[i].0, at + word.trim_end_matches(|c: char| c.is_ascii_punctuation()).len()))
        })
        .collect();
    ends.into_iter().filter_map(move |(start, end)| Some((text.get(start..end)?, text.get(end..)?)))
}

/// "Hey Carl" in the opening words: a greeting, then the name (or one of the
/// spellings it is also heard as).
fn hey_name(words: &[(usize, &str)], starts: usize, wake: &WakeWords) -> Option<(usize, usize)> {
    let bares: Vec<String> = words.iter().map(|(_, w)| bare(w)).collect();
    for i in 0..starts {
        if !bares[..i].iter().all(|w| w.is_empty() || LEAD_INS.contains(&w.as_str())) {
            break;
        }
        if !GREETINGS.contains(&bares[i].as_str()) {
            continue;
        }
        if let Some(len) = wake.name_at(&bares, i + 1) {
            let (last_at, last_w) = words[i + len];
            // The name's word ends where its letters end: "Carl," leaves the comma.
            let end = last_at + last_w.trim_end_matches(|c: char| c.is_ascii_punctuation()).len();
            return Some((words[i].0, end));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vox() -> WakeWords {
        WakeWords::default()
    }
    fn carl() -> WakeWords {
        WakeWords::new("Carl", &["Karl"])
    }
    fn rest<'a>(text: &'a str, wake: &WakeWords) -> Option<(&'a str, bool)> {
        after_wake_word(text, wake).map(|w| (w.rest, w.by_name))
    }

    #[test]
    fn no_name_means_hey_vox() {
        assert_eq!(vox().name(), "Vox");
        assert_eq!(WakeWords::named("  ").name(), "Vox");
        assert_eq!(rest("Hey Vox tell Hermes hi", &vox()), Some((" tell Hermes hi", true)));
        assert_eq!(rest("So, VoxCtrl, notes buy milk", &vox()), Some((", notes buy milk", false)));
        assert_eq!(rest("Hey box, notes", &vox()), Some((" notes", true)));
        assert_eq!(rest("They voxelize notes and models", &vox()), None);
        assert_eq!(rest("an ordinary sentence", &vox()), None);
    }

    #[test]
    fn only_a_lead_in_before_the_phrase_opens_a_command() {
        let opens = |text: &str, wake: &WakeWords| after_wake_word(text, wake).map(|w| w.opens);
        assert_eq!(opens("Hey Vox, notes", &vox()), Some(true));
        assert_eq!(opens("So, um, okay, hey box, notes", &vox()), Some(true));
        assert_eq!(opens("so um okay hey Mary Ann, notes", &WakeWords::named("Mary Ann")), Some(true));
        assert_eq!(opens("I use Vox Control every day", &vox()), Some(false));
        assert_eq!(opens("the box control panel is broken", &vox()), Some(false));
    }

    #[test]
    fn a_command_to_another_name_is_split_after_it() {
        let split = |text| after_any_name(text).collect::<Vec<_>>();
        assert_eq!(
            split("Hey Capri, find pictures"),
            [("Hey Capri", ", find pictures"), ("Hey Capri, find", " pictures")]
        );
        assert_eq!(split("so hey Mary Ann, notes")[1], ("hey Mary Ann", ", notes"));
        assert!(split("I said hey Capri, notes").is_empty());
        assert!(split("hey").is_empty());
    }

    #[test]
    fn a_name_replaces_hey_vox_and_vox_control_stays() {
        assert_eq!(rest("Hey Carl, what's the weather", &carl()), Some((", what's the weather", true)));
        assert_eq!(rest("Okay, hey Carl what's the weather", &carl()), Some((" what's the weather", true)));
        assert_eq!(rest("Hi Carl, what's the weather", &carl()), Some((", what's the weather", true)));
        assert_eq!(rest("Hey Karl, what's the weather", &carl()), Some((", what's the weather", true)));
        assert_eq!(rest("Hey Carl's, what's the weather", &carl()).map(|r| r.1), Some(true));
        assert_eq!(rest("Vox Control, notes buy milk", &carl()), Some((", notes buy milk", false)));
        assert_eq!(rest("Box control notes buy milk", &carl()), Some((" notes buy milk", false)));
        // "Hey Vox" is the phrase only for an agent without a name.
        assert_eq!(rest("Hey Vox, notes buy milk", &carl()), None);
        assert_eq!(rest("Hey box, notes buy milk", &carl()), None);
    }

    #[test]
    fn a_name_alone_or_mid_sentence_is_not_a_wake_phrase() {
        for said in [
            "Carl, what's the weather",
            "I told Carl about it",
            "Hey, call mom when you can",
            "Hey car, start",
            "I was going to say hey Carl but he left",
            "Hey Carla, see you soon",
        ] {
            assert_eq!(rest(said, &carl()), None, "{said}");
        }
    }

    #[test]
    fn long_names_and_names_of_several_words() {
        let jarvis = WakeWords::named("Jarvis");
        assert_eq!(rest("Hey Jarvas, lights off", &jarvis).map(|r| r.1), Some(true));
        let robot = WakeWords::named("Mister Robot");
        assert_eq!(rest("Hey mister robot, lights off", &robot), Some((", lights off", true)));
        assert_eq!(rest("Hey mister, lights off", &robot), None);
        let hermes = WakeWords::named("Hermes");
        assert_eq!(rest("Hey her mess, lights off", &hermes), Some((", lights off", true)));
    }
}
