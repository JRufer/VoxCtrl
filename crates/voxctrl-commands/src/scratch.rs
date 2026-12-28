//! "Scratch that": take the last dictation back out of the text field.

/// The whole of `text` is the command. In a longer sentence the words are
/// just words.
pub fn is_scratch_that(text: &str) -> bool {
    let mut words = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    words.next().is_some_and(|w| w.eq_ignore_ascii_case("scratch"))
        && words.next().is_some_and(|w| w.eq_ignore_ascii_case("that"))
        && words.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_on_its_own() {
        for said in ["Scratch that.", "scratch that", " Scratch, that! "] {
            assert!(is_scratch_that(said), "{said:?}");
        }
        for said in ["", "scratch", "Scratch that itch", "Please scratch that", "scratch that scratch that"] {
            assert!(!is_scratch_that(said), "{said:?}");
        }
    }
}
