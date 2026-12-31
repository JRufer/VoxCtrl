//! Voice commands for the AI agent.
//!
//! Said to the agent by name: "Hey Carl, what's on my calendar?", "Hey Carl,
//! new conversation, …", "Hey Carl, we're done", "Hey Carl, stop".
//!
//! Or after "Vox Control" (or "Hey Vox" when the agent has no name): "Vox
//! Control, tell Carl …", "reply to Carl …", "new Carl conversation …", "done
//! with Carl", "stop".
//!
//! Nothing matches without a wake phrase, so ordinary dictation that happens
//! to mention the agent is typed, not sent.

use crate::target::{complete, match_target, match_target_exactly, TargetCommand, TargetName};
use crate::text::{bare, bare_words, clean_payload, fold_case, levenshtein_distance, trim_opening, words_with_offsets};
use crate::wake::{after_wake_word, sounds_like_vox, WakeWords, MAX_LEAD_IN_WORDS};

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

/// How far into what follows the wake phrase the agent's name may start:
/// "can you please send this message over to Hermes" is about the limit.
const MAX_WORDS_BEFORE_NAME: usize = 9;

/// Words that may stand between the wake phrase and the agent's name in a
/// plain "send": the verbs people use for it, and filler.
const SEND_WORDS: &[&str] = &[
    "send", "tell", "ask", "message", "text", "ping", "pass", "forward", "give", "say", "this", "that", "it", "to",
    "over", "on", "for", "the", "a", "my", "please", "can", "could", "would", "you", "just", "hey", "ok", "okay",
    "and", "let", "know", "have", "get",
];
/// Hands-free mode (`segment_end`): words that, said last before a lone
/// "send", leave the sentence hanging, so the "send" is part of it: "I'll …
/// send", "please send", "did you send", "to send". Prepositions, articles,
/// possessives, auxiliaries and modals, subject pronouns, conjunctions,
/// negations, the adverbs that sit between a subject and its verb, copulas
/// ("if it's send"), names of send features ("undo send", "schedule send")
/// and "send" itself ("send send"). Folded, with straight apostrophes.
pub(crate) const DANGLING_WORDS: &str = "\
    to for of with at by from in into on onto about via per than like as re auto \
    the a an my your his our their some any every each no whose \
    do does did don't doesn't didn't dont doesnt didnt will would shall should can could may might must won't \
    wouldn't shan't shouldn't can't cannot couldn't mustn't mightn't wont wouldnt shouldnt cant couldnt mustnt \
    is are was were am be been being isn't aren't wasn't weren't have has had haven't hasn't hadn't gonna wanna \
    gotta need needs want wants let lets let's go goes going come help try please kindly ought used \
    i we they he she who i'll we'll you'll they'll he'll she'll it'll that'll who'll ill youll theyll i'd we'd \
    you'd they'd he'd she'd id youd theyd i'm we're you're they're im youre theyre someone somebody anyone \
    anybody everyone everybody nobody people \
    and or nor but plus so then if unless because cause cuz until till before after once while when whenever \
    where what which why how whether \
    not never just also still already always usually often sometimes probably maybe definitely really actually \
    finally only even ever both either all quickly immediately automatically accidentally should've could've \
    would've \
    it's its that's thats what's whats there's theres here's heres he's she's who's where's which's \
    undo unsend resend schedule scheduled delayed instant quick mass bulk ahead free dare dares dared \
    send";

/// Words after which "you" or "me" end a finished thought ("thank you", "see
/// you", "call me"): any other word before them leaves "you"/"me" as the
/// subject of the "send" ("did you send", "let me send").
pub(crate) const YOU_ENDERS: &str = "\
    thank thanks love miss see bless meet are were for with to about of from call text tell \
    told ask asked show showed email ping message remind give gave trust hear";

/// Words that take "you" or "me" as a subject of a bare verb right after them:
/// "let me send", "help us send", "make him send". [`YOU_ENDERS`] wins only
/// for "you"; "me"/"us"/"him"/"her"/"them" after these dangle.
pub(crate) const BARE_VERB_CAUSERS: &str = "\
    let lets help helps helped make makes made have has had watch watches watched saw see sees hear hears heard \
    notice noticed feel felt";

/// Auxiliaries that, said just before a subject, turn "send" into the verb of
/// a question: "did it send", "will Sarah send", "should this send".
pub(crate) const QUESTION_AUXILIARIES: &str = "\
    do does did will would shall should can could may might must don't doesn't didn't won't wouldn't can't \
    couldn't shouldn't let lets let's";

/// Words a sentence uses to talk about the word "send" rather than to give
/// it: "the button that says send", "type the word send", "hit send". One of
/// these in the four words before a lone "send", in its own sentence, means it is typed.
pub(crate) const QUOTING_WORDS: &str = "\
    say says said saying type types typed typing write writes wrote written writing word words called named \
    button buttons hit hits hitting press presses pressed pressing click clicks clicked clicking tap taps tapped \
    tapping label labeled labelled reads read spell spells spelled spelt quote quotes quoted icon key select \
    selected choose chose option menu verb noun mean means meant pronounce pronounced translate translated shout \
    shouted yell yelled whisper whispered titled command letters spelling lowercase uppercase caps enter ctrl \
    shift";

/// The [`SEND_WORDS`] that on their own say "this is for the agent".
const VERB_WORDS: &[&str] = &["send", "tell", "ask", "message", "ping", "forward"];
const REPLY_WORDS: &[&str] = &["reply", "respond", "answer", "back"];
const NEW_WORDS: &[&str] = &["new", "fresh", "start", "begin", "another"];
const END_WORDS: &[&str] = &["done", "finished", "finish", "end", "close", "goodbye", "bye", "through"];
/// After the name in "new Hermes conversation" and "end the Hermes chat".
const CONVERSATION_WORDS: &[&str] = &["conversation", "chat", "thread", "session"];
const STOP_PHRASES: &[&str] =
    &["stop", "stop talking", "stop speaking", "be quiet", "quiet", "shut up", "cancel", "cancel that", "stop that"];
/// Words that may surround an ending said to the agent by name: "we're done",
/// "I'm finished with you", "end the conversation", "that's all, goodbye".
const END_COMPANIONS: &[&str] = &[
    "we're", "were", "we", "are", "i'm", "im", "i", "am", "all", "that's", "thats", "the", "this", "our", "with",
    "you", "for", "now", "today", "thanks", "thank", "ok", "okay", "so",
];
/// Words that may lead into a new conversation said to the agent by name:
/// "new conversation", "let's start a new chat".
const NEW_COMPANIONS: &[&str] = &["a", "the", "let's", "lets", "please", "ok", "okay", "so", "and"];

/// How "hey" comes back when the engine does not know the phrase.
const HEY_WORDS: &[&str] = &["hey", "hay", "hei", "heya"];
/// Shorter stand-ins for "hey": only trusted in front of a word that sounds like "vox".
const WEAK_HEY_WORDS: &[&str] = &["a", "eh", "he", "hi", "they", "pay", "okay"];
const CONTROL_WORDS: &[&str] = &["control", "controls", "controlled", "controller", "ctrl", "ctl", "kontrol"];
const VOX_MISHEARD: &[&str] = &["vaux", "vogue", "volks", "vaults", "vocs", "vax", "vos", "voss", "boss"];

fn is_in(word: &str, set: &[&str]) -> bool {
    set.contains(&word)
}

/// [`sounds_like_vox`], and words a letter away from "vox" or known to be written for it.
fn loosely_vox(word: &str) -> bool {
    !word.is_empty() && (sounds_like_vox(word) || levenshtein_distance(word, "vox") <= 1 || is_in(word, VOX_MISHEARD))
}

/// What follows a wake phrase too garbled for [`after_wake_word`], near the
/// start of `text`: "Hey Vaughn", "Hayvox", "A box", "Vogue control",
/// "Boxcontrol". `None` when there is none.
///
/// This is far looser than [`after_wake_word`], which is safe only because
/// [`parse_agent_command`] goes on to demand a sending word and the agent's
/// name right after it. It must not be used to decide anything on its own.
fn after_garbled_wake_word(text: &str) -> Option<&str> {
    let folded = fold_case(text);
    let spans = words_with_offsets(&folded);
    let words: Vec<String> = spans.iter().map(|(_, w)| bare(w)).collect();
    let end_of = |i: usize| spans[i].0 + spans[i].1.len();
    for i in 0..words.len().min(MAX_LEAD_IN_WORDS + 1) {
        let first = words[i].as_str();
        let one =
            HEY_WORDS.iter().any(|h| first.len() > h.len() && first.starts_with(h) && loosely_vox(&first[h.len()..]))
                || CONTROL_WORDS.iter().any(|c| {
                    first.len() > c.len()
                        && first.ends_with(c)
                        && loosely_vox(first[..first.len() - c.len()].trim_end_matches(['-', '_']))
                })
                || (first.chars().count() >= 6 && levenshtein_distance(first, "voxctrl") <= 2);
        if one {
            return Some(&text[end_of(i)..]);
        }
        let Some(second) = words.get(i + 1).filter(|w| !w.is_empty()) else {
            continue;
        };
        let two = is_in(first, HEY_WORDS)
            || (is_in(first, WEAK_HEY_WORDS) && loosely_vox(second))
            || (loosely_vox(first) && is_in(second, CONTROL_WORDS));
        if two {
            return Some(&text[end_of(i + 1)..]);
        }
    }
    None
}

/// Parse `text` as a command for the agent. `targets` are the output targets
/// that can be named: "Hey Carl, notes, buy milk" is for the notes target,
/// not the agent. `None` when it has no wake phrase or is about something
/// else, so it can go on to be matched against targets or typed.
pub fn parse_agent_command(text: &str, wake: &WakeWords, targets: &[TargetName]) -> Option<AgentCommand> {
    if let Some(woken) = after_wake_word(text, wake) {
        // The person's own commands come before anything the agent could make
        // of the words.
        if match_target(woken.rest, targets).is_some() {
            return None;
        }
        if woken.by_name {
            return said_to_agent(woken.rest);
        }
        return parse_after(woken.rest, wake, false);
    }
    // A speech engine that has never heard of "Vox" writes something else for
    // it. Accept a much looser opening, but only when what follows is
    // unmistakably a message for the agent.
    parse_after(after_garbled_wake_word(text)?, wake, true)
}

/// The target command in speech with no wake phrase in force, for the moments
/// when plain speech would go to the agent (its reply window, a conversation):
/// an exact command still wins. A wake phrase that isn't the one in force
/// ("Hey Vox" to an agent called Carl) may come first.
pub fn parse_plain_target_command(text: &str, targets: &[TargetName]) -> Option<TargetCommand> {
    match_target_exactly(text, targets)
        .or_else(|| complete(match_target(after_garbled_wake_word(text)?, targets)?, targets))
}

/// What follows "Hey Carl": anything that is not another command is for Carl.
fn said_to_agent(rest: &str) -> Option<AgentCommand> {
    let spoken = bare_words(rest);
    if spoken.is_empty() {
        return None;
    }
    if is_in(&spoken.join(" "), STOP_PHRASES) {
        return Some(AgentCommand::Stop);
    }
    if spoken.iter().any(|w| is_in(w, END_WORDS))
        && spoken.iter().all(|w| is_in(w, END_WORDS) || is_in(w, CONVERSATION_WORDS) || is_in(w, END_COMPANIONS))
    {
        return Some(AgentCommand::End);
    }
    // "new conversation, …": the opening words, up to and including the
    // conversation word, are the command and the rest is the message.
    let folded = fold_case(rest);
    let spans = words_with_offsets(&folded);
    let words: Vec<String> = spans.iter().map(|(_, w)| bare(w)).collect();
    if let Some(conv) = words.iter().position(|w| is_in(w, CONVERSATION_WORDS)) {
        let lead = &words[..conv];
        let opens = lead.iter().any(|w| is_in(w, NEW_WORDS))
            && lead.iter().all(|w| w.is_empty() || is_in(w, NEW_WORDS) || is_in(w, NEW_COMPANIONS));
        if opens {
            let after = spans.get(conv + 1).map_or(rest.len(), |(at, _)| *at);
            let text = trim_opening(&rest[after..]).to_string();
            return (!text.is_empty()).then_some(AgentCommand::Send { text, new_conversation: true });
        }
    }
    let text = trim_opening(rest).to_string();
    Some(AgentCommand::Send { text, new_conversation: false })
}

/// What follows "Vox Control": the agent's name must follow, after words that
/// say what to do with it.
fn parse_after(after: &str, wake: &WakeWords, garbled: bool) -> Option<AgentCommand> {
    let folded = fold_case(after);
    let spans = words_with_offsets(&folded);
    let words: Vec<String> = spans.iter().map(|(_, w)| bare(w)).collect();

    let spoken: Vec<&str> = words.iter().map(String::as_str).filter(|w| !w.is_empty()).collect();
    if is_in(&spoken.join(" "), STOP_PHRASES) {
        // "Stop" after a garbled wake phrase could be anything: it is typed.
        return (!garbled).then_some(AgentCommand::Stop);
    }

    let (name_start, name_len) =
        (0..words.len().min(MAX_WORDS_BEFORE_NAME + 1)).find_map(|at| wake.name_at(&words, at).map(|len| (at, len)))?;
    let mut name_end = name_start + name_len;
    let before: Vec<&str> = words[..name_start].iter().map(String::as_str).filter(|w| !w.is_empty()).collect();
    let has = |set: &[&str]| before.iter().any(|w| set.contains(w));
    let known = |w: &&str| {
        is_in(w, SEND_WORDS)
            || is_in(w, REPLY_WORDS)
            || is_in(w, NEW_WORDS)
            || is_in(w, END_WORDS)
            || is_in(w, CONVERSATION_WORDS)
            || *w == "with"
            || *w == "talking"
    };
    // An unexpected word before the name means this sentence is about
    // something else ("hey vox notes I emailed Hermes yesterday").
    if !before.iter().all(known) {
        return None;
    }
    // After a garbled wake phrase the name alone is not enough ("Hey Sam,
    // Hermes is down"): a word that says what to do must come first.
    if garbled && !(has(VERB_WORDS) || has(REPLY_WORDS) || has(NEW_WORDS) || has(END_WORDS)) {
        return None;
    }
    // "new Hermes conversation": the word after the name belongs to the command.
    if words.get(name_end).is_some_and(|w| is_in(w, CONVERSATION_WORDS)) && (has(NEW_WORDS) || has(END_WORDS)) {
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

/// Endings said without the agent's name inside a hands-free conversation,
/// besides the [`END_WORDS`] with their companions ("we're done", "goodbye").
const CONVERSATION_ENDINGS: &[&str] =
    &["that's all", "thats all", "that is all", "that'll be all", "thatll be all", "nothing else"];

/// What a turn of a hands-free conversation with the agent means when it isn't
/// said to the agent by name: [`AgentCommand::End`] for "we're done",
/// "goodbye", "that's all, thanks"; [`AgentCommand::Stop`] for "stop", "be
/// quiet"; `None` for everything else, which is the next thing said to the
/// agent. Only the whole turn counts: "I'm done with the report, what's next?"
/// is a message.
pub fn parse_conversation_turn(text: &str) -> Option<AgentCommand> {
    let spoken = bare_words(text);
    if spoken.is_empty() {
        return None;
    }
    let said = spoken.join(" ");
    if is_in(&said, STOP_PHRASES) {
        return Some(AgentCommand::Stop);
    }
    let polite = |w: &String| is_in(w, END_COMPANIONS) || is_in(w, &["bye", "goodbye", "good", "please"]);
    let ending = CONVERSATION_ENDINGS.iter().find(|e| said.starts_with(*e) || said.ends_with(*e));
    if let Some(e) = ending {
        let rest = said.replacen(e, " ", 1);
        if rest.split_whitespace().all(|w| polite(&w.to_string())) {
            return Some(AgentCommand::End);
        }
    }
    if spoken.iter().any(|w| is_in(w, END_WORDS))
        && spoken.iter().all(|w| is_in(w, END_WORDS) || is_in(w, CONVERSATION_WORDS) || polite(w))
    {
        return Some(AgentCommand::End);
    }
    None
}

/// What a dictation inside the reply window, or while the agent waits for an
/// approval, means as a yes or no. `None` when it is neither.
pub fn parse_yes_no(text: &str) -> Option<bool> {
    let said = bare_words(text).join(" ");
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
    if is_in(&said, YES) {
        Some(true)
    } else if is_in(&said, NO) {
        Some(false)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> WakeWords {
        WakeWords::named(name)
    }
    fn parse(said: &str, name: &str) -> Option<AgentCommand> {
        parse_agent_command(said, &named(name), &[])
    }
    fn send(text: &str) -> Option<AgentCommand> {
        Some(AgentCommand::Send { text: text.into(), new_conversation: false })
    }

    // "Vox Control" + "tell <name>": the long form, for any name.

    #[test]
    fn the_ways_people_say_send_this_to_the_agent() {
        for said in [
            "Vox Control, send this to Hermes: check whether the backup ran",
            "Vox Control tell Hermes check whether the backup ran",
            "vox control, ask hermes, check whether the backup ran",
            "Vox Control, can you please send this to Hermes. check whether the backup ran",
            "Okay, Vox Control, message Hermes check whether the backup ran",
            "VoxCtrl Hermes, check whether the backup ran",
        ] {
            assert_eq!(parse(said, "Hermes"), send("check whether the backup ran"), "{said}");
        }
    }

    #[test]
    fn mishearings_of_the_name_still_reach_it() {
        for said in [
            "Vox Control, tell her mess the build is green",
            "Vox Control, tell Hermies the build is green",
            "Vox Control, tell Hermès the build is green",
            "Vox Control, tell Hermis the build is green",
            "Box control, tell Hermes the build is green",
        ] {
            assert_eq!(parse(said, "Hermes"), send("the build is green"), "{said}");
        }
    }

    #[test]
    fn replies_new_conversations_endings_and_stops() {
        assert_eq!(
            parse("Vox Control, reply to Hermes: yes, use the second one", "Hermes"),
            Some(AgentCommand::Reply { text: "yes, use the second one".into() })
        );
        assert_eq!(
            parse("Vox Control, new Hermes conversation. What's on my calendar?", "Hermes"),
            Some(AgentCommand::Send { text: "What's on my calendar?".into(), new_conversation: true })
        );
        assert_eq!(
            parse("Vox Control, start a new conversation with Hermes, what's on my calendar", "Hermes"),
            Some(AgentCommand::Send { text: "what's on my calendar".into(), new_conversation: true })
        );
        for said in
            ["Vox Control, done with Hermes.", "VoxCtrl, end the Hermes conversation", "vox control goodbye hermes"]
        {
            assert_eq!(parse(said, "Hermes"), Some(AgentCommand::End), "{said}");
        }
        for said in ["Vox Control, stop.", "VoxCtrl stop talking", "Vox control, be quiet"] {
            assert_eq!(parse(said, "Hermes"), Some(AgentCommand::Stop), "{said}");
        }
    }

    #[test]
    fn ordinary_dictation_and_other_commands_are_left_alone() {
        for said in [
            // No wake phrase.
            "Tell Hermes the build is green",
            "I asked Hermes about it yesterday",
            // A wake phrase, but the sentence is about something else.
            "Vox Control, notes I emailed Hermes yesterday about the build",
            "Vox Control, add this to my notes: tell Hermes about the build",
            // The name with nothing to send.
            "Vox Control, tell Hermes",
            // Stop needs to be the whole command.
            "Vox Control, stop the presses and tell everyone",
        ] {
            assert_eq!(parse(said, "Hermes"), None, "{said}");
        }
    }

    #[test]
    fn another_agent_name_works_the_same_way() {
        assert_eq!(parse("Vox Control, ask Jarvis what time it is", "Jarvis"), send("what time it is"));
        assert_eq!(parse("Vox Control, ask Jarvas what time it is", "Jarvis"), send("what time it is"));
        assert_eq!(parse("Vox Control, tell Bob what time it is", "Bob"), send("what time it is"));
        // Short names get no tolerance: "Al" must not match "all".
        assert_eq!(parse("Vox Control, tell all of them hello", "Al"), None);
        // Another name is not the agent's.
        assert_eq!(parse("Vox Control, tell Hermes what time it is", "Bob"), None);
    }

    // "Hey <name>": said to the agent directly.

    #[test]
    fn hey_and_the_name_sends_whatever_follows() {
        assert_eq!(parse("Hey Carl, what's on my calendar today?", "Carl"), send("what's on my calendar today?"));
        assert_eq!(parse("Okay, hey Carl. Turn off the lights", "Carl"), send("Turn off the lights"));
        assert_eq!(parse("Hi Carl, that was great", "Carl"), send("that was great"));
        assert_eq!(parse("Hey Carl, tell me a joke", "Carl"), send("tell me a joke"));
        assert_eq!(
            parse_agent_command("Hey Karl, what's the time", &WakeWords::new("Carl", &["Karl"]), &[]),
            send("what's the time")
        );
        // With no name, "Hey Vox" is the agent's.
        assert_eq!(parse("Hey Vox, what's on my calendar?", ""), send("what's on my calendar?"));
        assert_eq!(parse("Hey box, what's on my calendar?", ""), send("what's on my calendar?"));
    }

    #[test]
    fn hey_and_the_name_with_a_command() {
        assert_eq!(parse("Hey Carl, stop.", "Carl"), Some(AgentCommand::Stop));
        assert_eq!(parse("Hey Carl, be quiet", "Carl"), Some(AgentCommand::Stop));
        for said in
            ["Hey Carl, we're done.", "Hey Carl, goodbye", "Hey Carl, end the conversation", "hey carl i'm finished"]
        {
            assert_eq!(parse(said, "Carl"), Some(AgentCommand::End), "{said}");
        }
        assert_eq!(
            parse("Hey Carl, new conversation. What's on my calendar?", "Carl"),
            Some(AgentCommand::Send { text: "What's on my calendar?".into(), new_conversation: true })
        );
        assert_eq!(
            parse("Hey Carl, let's start a new chat: plan my week", "Carl"),
            Some(AgentCommand::Send { text: "plan my week".into(), new_conversation: true })
        );
        // Not endings or new conversations: messages that use the words.
        assert_eq!(parse("Hey Carl, finish the report outline", "Carl"), send("finish the report outline"));
        assert_eq!(parse("Hey Carl, start the dishwasher", "Carl"), send("start the dishwasher"));
    }

    #[test]
    fn hey_and_the_name_leaves_targets_and_other_dictation_alone() {
        let targets = [TargetName::new("notes", "Notes")];
        let carl = named("Carl");
        assert_eq!(parse_agent_command("Hey Carl, notes, buy milk", &carl, &targets), None);
        assert_eq!(parse_agent_command("Hey Carl, add this to my notes: buy milk", &carl, &targets), None);
        for said in
            ["Carl, what's the weather", "Hey, call mom", "I said hey Carl to him", "Hey Carl.", "Hey Vox, hello"]
        {
            assert_eq!(parse(said, "Carl"), None, "{said}");
        }
        // "Vox Control" still reaches the agent by name.
        assert_eq!(parse("Vox Control, tell Carl hello", "Carl"), send("hello"));
    }

    // A garbled "Vox Control" or "Hey Vox".

    #[test]
    fn a_garbled_wake_phrase_still_sends_when_the_rest_is_clearly_for_the_agent() {
        for said in [
            "Hey Vaughn, tell Hermes the build is green",
            "Hey books, send this to Hermes: the build is green",
            "Hayvox, tell Hermes the build is green",
            "Heybox tell Hermes the build is green",
            "A box, tell Hermes the build is green",
            "He fox, ask Hermes the build is green",
            "Vogue control, tell Hermes the build is green",
            "Boss control, send this to Hermes, the build is green",
            "Boxcontrol, tell Hermes the build is green",
            "Vox-control tell Hermes the build is green",
            "Voxctl, tell Hermes the build is green",
            "Okay, hay vos, tell her mess the build is green",
        ] {
            assert_eq!(parse(said, "Hermes"), send("the build is green"), "{said}");
        }
        assert_eq!(
            parse("Hey Vaughn, reply to Hermes: sounds good", "Hermes"),
            Some(AgentCommand::Reply { text: "sounds good".into() })
        );
        assert_eq!(parse("Hey books, done with Hermes", "Hermes"), Some(AgentCommand::End));
    }

    #[test]
    fn a_garbled_wake_phrase_is_not_enough_on_its_own() {
        for said in [
            "Hey Sam, Hermes is down again",
            "Hey Sam, the Hermes server is down",
            "Hey Sam, I told Hermes about the build",
            "Hey Sam, stop",
            "Please tell Hermes the build is green",
            "Hi Sam, tell Hermes the build is green",
            "A quick note: tell Hermes the build is green",
            "I lost control, tell Hermes the build is green",
            "Take control and tell Hermes the build is green",
        ] {
            assert_eq!(parse(said, "Hermes"), None, "{said}");
        }
        // The reply window asks whether a dictation opens with a wake phrase;
        // the loose rules must not answer that.
        assert_eq!(after_wake_word("Hey Sam, that works for me", &named("Hermes")), None);
        assert_eq!(after_wake_word("A fix would be to restart it", &named("Hermes")), None);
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

    #[test]
    fn a_conversation_ends_or_stops_without_the_name() {
        for end in [
            "We're done.",
            "Done",
            "Goodbye!",
            "OK, bye.",
            "That's all, thanks.",
            "Thanks, that's all",
            "I'm finished.",
            "Nothing else.",
            "We're done with this conversation",
        ] {
            assert_eq!(parse_conversation_turn(end), Some(AgentCommand::End), "{end}");
        }
        for stop in ["Stop.", "Be quiet", "stop talking"] {
            assert_eq!(parse_conversation_turn(stop), Some(AgentCommand::Stop), "{stop}");
        }
        for message in [
            "",
            "I'm done with the report, what's next?",
            "Is that all of them?",
            "That's all I had for the list, add milk too",
            "Finish the email",
            "End it at five",
            "Thanks",
            "Move it to Friday",
            "Close the door",
        ] {
            assert_eq!(parse_conversation_turn(message), None, "{message}");
        }
    }
}
