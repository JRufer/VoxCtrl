//! Having a transcript turned into notes, in pieces the service takes.

use std::future::Future;

use crate::note::Summary;

/// The most characters in a piece: the service takes 16,000.
pub const MAX_PIECE: usize = 15_000;

/// Have `transcript` turned into notes: `summarise` each piece, then
/// `combine` them into one. Each call is a turn of the plan, so the pieces
/// done are handed to `progress` as they come, and those in `done` are not
/// asked for again when a later call failed and the user tries once more.
pub async fn write<S, SF, C, CF>(
    transcript: &str,
    done: Vec<Summary>,
    mut summarise: S,
    combine: C,
    mut progress: impl FnMut(&[Summary]),
) -> Result<Summary, String>
where
    S: FnMut(String) -> SF,
    SF: Future<Output = Result<Summary, String>>,
    C: FnOnce(Vec<Summary>) -> CF,
    CF: Future<Output = Result<Summary, String>>,
{
    let pieces = split(transcript);
    if pieces.is_empty() {
        return Err("Nothing was said, so there is nothing to write notes from.".into());
    }
    let mut notes = done;
    notes.truncate(pieces.len());
    for piece in &pieces[notes.len()..] {
        notes.push(summarise(piece.clone()).await?);
        progress(&notes);
    }
    if notes.len() == 1 {
        return Ok(notes.remove(0));
    }
    combine(notes).await
}

/// `transcript` in pieces of about the same length, none over [`MAX_PIECE`]
/// characters, each ending with a sentence where there is one to end.
pub fn split(transcript: &str) -> Vec<String> {
    let chars: Vec<char> = transcript.trim().chars().collect();
    let mut rest = &chars[..];
    let mut pieces = Vec::new();
    while rest.len() > MAX_PIECE {
        let even = rest.len() / rest.len().div_ceil(MAX_PIECE);
        let sentence = |&i: &usize| match rest[i - 1] {
            '。' | '？' | '！' => true,
            '.' | '?' | '!' => rest[i] == ' ',
            _ => false,
        };
        let end = (even..MAX_PIECE)
            .find(sentence)
            .or_else(|| (even..=MAX_PIECE).rev().find(|&i| rest[i] == ' '))
            .unwrap_or(MAX_PIECE);
        pieces.push(rest[..end].iter().collect::<String>().trim().to_string());
        rest = &rest[end..];
        while rest.first().is_some_and(|c| c.is_whitespace()) {
            rest = &rest[1..];
        }
    }
    if !rest.is_empty() {
        pieces.push(rest.iter().collect());
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn summary(text: &str) -> Summary {
        Summary { summary: text.into(), ..Summary::default() }
    }

    #[test]
    fn a_long_transcript_is_split_evenly_at_sentences() {
        assert_eq!(split("  Short.  "), vec!["Short."]);
        assert!(split("   ").is_empty());
        let long = "This is one sentence of the meeting. ".repeat(900);
        let pieces = split(&long);
        assert_eq!(pieces.len(), 3);
        assert!(pieces.iter().all(|p| p.ends_with('.') && p.len() <= MAX_PIECE));
        let (min, max) = (pieces.iter().map(String::len).min(), pieces.iter().map(String::len).max());
        assert!(max.unwrap() - min.unwrap() < 200);
        assert_eq!(pieces.join(" "), long.trim());
    }

    #[test]
    fn text_without_sentences_or_spaces_is_still_split() {
        assert_eq!(split(&"é".repeat(MAX_PIECE + 1)).concat().chars().count(), MAX_PIECE + 1);
        let words = "word ".repeat(4000);
        assert!(split(&words).iter().all(|p| p.starts_with("word") && p.ends_with("word")));
        assert_eq!(split(&"文。".repeat(10_000)).concat(), "文。".repeat(10_000));
    }

    #[tokio::test]
    async fn a_piece_already_done_is_not_asked_for_again() {
        let long = "This is one sentence of the meeting. ".repeat(900);
        let saved = RefCell::new(Vec::new());
        let calls = RefCell::new(0);
        let first = write(
            &long,
            vec![],
            |_| {
                *calls.borrow_mut() += 1;
                let n = *calls.borrow();
                async move {
                    if n == 2 {
                        Err("no turns left".into())
                    } else {
                        Ok(summary(&format!("p{n}")))
                    }
                }
            },
            |_| async { unreachable!() },
            |done| *saved.borrow_mut() = done.to_vec(),
        )
        .await;
        assert_eq!(first, Err("no turns left".into()));
        assert_eq!(*saved.borrow(), vec![summary("p1")]);

        let asked = RefCell::new(0);
        let done = saved.borrow().clone();
        let second = write(
            &long,
            done,
            |_| {
                *asked.borrow_mut() += 1;
                async { Ok(summary("again")) }
            },
            |all| async move { Ok(summary(&all.iter().map(|s| s.summary.as_str()).collect::<Vec<_>>().join("+"))) },
            |_| (),
        )
        .await;
        assert_eq!(second, Ok(summary("p1+again+again")));
        assert_eq!(*asked.borrow(), 2);
    }

    #[tokio::test]
    async fn one_piece_needs_no_combining_and_silence_asks_nothing() {
        let one = write("Hi.", vec![], |t| async move { Ok(summary(&t)) }, |_| async { unreachable!() }, |_| ()).await;
        assert_eq!(one, Ok(summary("Hi.")));
        let none = write(" ", vec![], |_| async { unreachable!() }, |_| async { unreachable!() }, |_| ()).await;
        assert!(none.unwrap_err().contains("Nothing was said"));
    }
}
