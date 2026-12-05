//! Turning an agent's reply into something worth saying aloud: markdown,
//! code and links are for the screen, and speech starts with the first whole
//! sentence instead of waiting for the last.

/// `text` as it should be spoken: no markdown marks, no code blocks, no raw
/// links. What is left out is still on the overlay.
pub fn speakable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_code = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            if !in_code {
                out.push_str(" There is code on screen. ");
            }
            in_code = !in_code;
            continue;
        }
        // A table's rows and rules read as noise; a `MEDIA:<path>` line is an
        // agent's attachment (Hermes's own speech, an image), not words.
        if in_code || (trimmed.starts_with('|') && trimmed.ends_with('|')) || trimmed.starts_with("MEDIA:") {
            continue;
        }
        let line = trimmed.trim_start_matches(['#', '>', ' ']);
        let line = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .or_else(|| line.strip_prefix("+ "))
            .unwrap_or(line);
        out.push_str(&inline(line));
        out.push(' ');
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// One line without emphasis marks, with `[words](link)` as its words and a
/// bare link as "a link".
fn inline(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('[') {
            if let Some((words, tail)) = after.split_once("](") {
                if let Some((_, tail)) = tail.split_once(')') {
                    if !words.contains('[') {
                        out.push_str(words);
                        rest = tail;
                        continue;
                    }
                }
            }
        }
        if rest.starts_with("http://") || rest.starts_with("https://") {
            let end = rest.find(|c: char| c.is_whitespace() || matches!(c, ')' | '>' | '"')).unwrap_or(rest.len());
            // A full stop that ends the sentence is not part of the address.
            let link = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
            out.push_str("a link");
            rest = &rest[link.len()..];
            continue;
        }
        let c = rest.chars().next().unwrap();
        // Underscores inside a word (file_name) stay; emphasis marks go.
        if !matches!(c, '*' | '`' | '~') {
            out.push(c);
        }
        rest = &rest[c.len_utf8()..];
    }
    out.replace("__", "")
}

/// Collects a reply as it streams and hands back each sentence once it is
/// whole, so speech can start before the reply has finished.
#[derive(Default)]
pub struct SentenceBuffer {
    pending: String,
    in_code: bool,
}

impl SentenceBuffer {
    /// Add more of the reply; returns the sentences it completed, speakable.
    pub fn push(&mut self, delta: &str) -> Vec<String> {
        const FENCE: &str = "```";
        self.pending.push_str(delta);
        let mut sentences = Vec::new();
        let say = |text: &str, sentences: &mut Vec<String>| {
            let spoken = speakable(text);
            if !spoken.is_empty() {
                sentences.push(spoken);
            }
        };
        loop {
            if self.in_code {
                // Nothing inside a code block is spoken: drop up to its end.
                match self.pending.find(FENCE) {
                    Some(close) => {
                        self.pending.drain(..close + FENCE.len());
                        self.in_code = false;
                    }
                    None => {
                        // Keep a tail that may be the start of the closing fence.
                        let keep = self.pending.len().saturating_sub(FENCE.len() - 1);
                        let keep = (keep..=self.pending.len()).find(|i| self.pending.is_char_boundary(*i)).unwrap();
                        self.pending.drain(..keep);
                        break;
                    }
                }
                continue;
            }
            let fence = self.pending.find(FENCE);
            let prose_end = fence.unwrap_or(self.pending.len());
            if let Some(end) = sentence_end(&self.pending[..prose_end]) {
                let sentence: String = self.pending.drain(..end).collect();
                say(&sentence, &mut sentences);
                continue;
            }
            let Some(open) = fence else { break };
            // A code block starts here: say what led up to it, then skip it.
            let lead: String = self.pending.drain(..open + FENCE.len()).collect();
            say(&lead[..open], &mut sentences);
            sentences.push("There is code on screen.".to_string());
            self.in_code = true;
        }
        sentences
    }

    /// The reply is over: whatever is left, speakable.
    pub fn finish(&mut self) -> Option<String> {
        self.in_code = false;
        let spoken = speakable(&std::mem::take(&mut self.pending));
        (!spoken.is_empty()).then_some(spoken)
    }
}

/// The byte just past the first complete sentence in `text`: a `.`, `!` or `?`
/// followed by whitespace, or a line break. `None` while the sentence may
/// still be growing. Short fragments are held back so "e.g. this" and "3. Do
/// that" are not spoken in pieces.
fn sentence_end(text: &str) -> Option<usize> {
    const MIN_CHARS: usize = 24;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for (n, &(i, c)) in chars.iter().enumerate() {
        let next = chars.get(n + 1).map(|(_, c)| *c);
        let ends = match c {
            '\n' => true,
            '!' | '?' => next.is_some_and(char::is_whitespace),
            '.' if next.is_some_and(char::is_whitespace) => {
                // "a.m.", "e.g." and initials end a sentence only when a new
                // one visibly starts after them; until that is known, wait.
                let word_start = chars[..n].iter().rposition(|(_, c)| c.is_whitespace()).map_or(0, |p| p + 1);
                let word: String = chars[word_start..n].iter().map(|(_, c)| *c).collect();
                if word.contains('.') || word.chars().count() == 1 {
                    match chars[n + 1..].iter().map(|(_, c)| *c).find(|c| !c.is_whitespace()) {
                        Some(after) => after.is_uppercase(),
                        None => return None,
                    }
                } else {
                    true
                }
            }
            _ => false,
        };
        if ends && n + 1 >= MIN_CHARS {
            return Some(i + c.len_utf8());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_attachment_line_is_not_read_out() {
        assert_eq!(speakable("Here you go.\nMEDIA:/root/voice-memos/hello.ogg\nDone."), "Here you go. Done.");
    }

    #[test]
    fn markdown_is_left_on_the_screen() {
        assert_eq!(speakable("**Done.** The `backup` ran at *2 a.m.*"), "Done. The backup ran at 2 a.m.");
        assert_eq!(speakable("## Result\n- one\n- two"), "Result one two");
        assert_eq!(speakable("See [the report](https://example.com/r?id=1) for more."), "See the report for more.");
        assert_eq!(speakable("It is at https://example.com/a/b."), "It is at a link.");
        assert_eq!(speakable("The file my_notes.txt is saved."), "The file my_notes.txt is saved.");
        assert_eq!(
            speakable("Run this:\n```bash\nrm -rf /tmp/x\n```\nThen restart."),
            "Run this: There is code on screen. Then restart."
        );
        assert_eq!(speakable("| a | b |\n|---|---|\n| 1 | 2 |\nTwo rows."), "Two rows.");
    }

    #[test]
    fn sentences_are_handed_over_as_they_complete() {
        let mut buffer = SentenceBuffer::default();
        assert!(buffer.push("The backup finished at ").is_empty());
        assert!(buffer.push("2:14 a.m. with no err").is_empty(), "a.m. does not end the sentence mid-stream");
        assert_eq!(buffer.push("ors. It was 4 "), vec!["The backup finished at 2:14 a.m. with no errors."]);
        assert!(buffer.push("gigabytes").is_empty());
        assert_eq!(buffer.finish().as_deref(), Some("It was 4 gigabytes"));
        assert_eq!(buffer.finish(), None);
    }

    #[test]
    fn a_code_block_split_across_pieces_is_never_spoken() {
        let mut buffer = SentenceBuffer::default();
        let mut spoken = Vec::new();
        for piece in [
            "Here is the script you asked for.\n```py",
            "thon\nprint('secret. words here')\n",
            "```\nRun it when you are ready. ",
        ] {
            spoken.extend(buffer.push(piece));
        }
        spoken.extend(buffer.finish());
        let all = spoken.join(" ");
        assert!(!all.contains("print") && !all.contains("secret"), "{all}");
        assert!(all.starts_with("Here is the script you asked for."), "{all}");
        assert_eq!(all.matches("code on screen").count(), 1, "{all}");
        assert!(all.contains("Run it when you are ready."), "{all}");
    }
}
