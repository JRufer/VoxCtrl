//! The hands-free corpus (hands_free_corpus.txt): every "N" line must never
//! be a send, and every "S" line must be one. The release bar is zero false
//! sends here (docs/voice-commands.md "Hands-free mode").

use voxctrl_commands::{end_part, EndPhrases, PartEnd};

struct Case {
    line: usize,
    send: bool,
    carried: String,
    transcript: String,
    expected: Option<String>,
}

fn cases() -> Vec<Case> {
    include_str!("hands_free_corpus.txt")
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|(i, l)| {
            let mut cols = l.split('\t');
            let kind = cols.next().unwrap();
            let said = cols.next().unwrap_or_else(|| panic!("line {}: no text", i + 1));
            let expected = cols.next().map(str::to_string);
            let (carried, transcript) = said.split_once(" || ").unwrap_or(("", said));
            assert!(kind == "N" || kind == "S", "line {}: kind {kind}", i + 1);
            Case {
                line: i + 1,
                send: kind == "S",
                carried: carried.to_string(),
                transcript: transcript.to_string(),
                expected,
            }
        })
        .collect()
}

#[test]
fn corpus_has_enough_cases() {
    let cases = cases();
    let never = cases.iter().filter(|c| !c.send).count();
    let sends = cases.len() - never;
    assert!(never >= 300, "{never} never-send cases");
    assert!(sends >= 50, "{sends} send cases");
}

#[test]
fn no_false_sends() {
    let phrases = EndPhrases::default();
    let false_sends: Vec<String> = cases()
        .iter()
        .filter(|c| !c.send)
        .filter_map(|c| match end_part(&c.carried, &c.transcript, &phrases) {
            PartEnd::Send { text } => {
                Some(format!("line {}: {:?} || {:?} -> {text:?}", c.line, c.carried, c.transcript))
            }
            PartEnd::Carry { .. } => None,
        })
        .collect();
    assert!(false_sends.is_empty(), "{} false sends:\n{}", false_sends.len(), false_sends.join("\n"));
}

#[test]
fn intended_sends() {
    let phrases = EndPhrases::default();
    let mut wrong = Vec::new();
    for c in cases().iter().filter(|c| c.send) {
        let got = end_part(&c.carried, &c.transcript, &phrases);
        let want = PartEnd::Send { text: c.expected.clone().unwrap_or_default() };
        if got != want {
            wrong.push(format!("line {}: {:?} || {:?} -> {got:?}", c.line, c.carried, c.transcript));
        }
    }
    assert!(wrong.is_empty(), "{} missed:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn a_carried_part_never_sends_without_its_own_phrase() {
    let phrases = EndPhrases::default();
    for c in cases() {
        let joined = format!("{} {}", c.carried, c.transcript);
        assert!(
            matches!(end_part(&joined, "", &phrases), PartEnd::Carry { .. }),
            "line {}: an empty part sent",
            c.line
        );
    }
}
