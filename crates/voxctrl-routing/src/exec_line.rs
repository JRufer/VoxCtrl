//! How an Execute Command target's command line becomes a program and its
//! arguments.
//!
//! No shell is involved. The line is split first and the spoken words are put
//! into the finished pieces afterwards, so whatever was said stays inside the
//! one argument it was meant for: "buy milk; rm x" is text, not two commands.

/// The programs that run one of their arguments as code, by file name.
const SHELLS: &[&str] = &["sh", "bash", "dash", "zsh", "fish", "ksh", "cmd", "powershell", "pwsh"];

const PLACEHOLDERS: [&str; 2] = ["{TEXT}", "{text}"];

/// A command line cut into pieces, still holding its placeholders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CommandLine {
    parts: Vec<String>,
}

pub(crate) fn has_placeholder(s: &str) -> bool {
    PLACEHOLDERS.iter().any(|p| s.contains(p))
}

fn fill(s: &str, text: &str) -> String {
    PLACEHOLDERS.iter().fold(s.to_string(), |s, p| s.replace(p, text))
}

impl CommandLine {
    /// Split at spaces, keeping what is inside single or double quotes
    /// together and dropping the quotes. A backslash is an ordinary character,
    /// since Windows paths are full of them. A line whose quotes don't pair up
    /// (`echo it's`) is split at every space with its quotes left in.
    pub(crate) fn parse(line: &str) -> Self {
        let parts = split_quoted(line).unwrap_or_else(|| line.split_whitespace().map(str::to_string).collect());
        Self { parts: parts.into_iter().map(|p| crate::targets::shellexpand_tilde(&p)).collect() }
    }

    /// The program, as written.
    pub(crate) fn program(&self) -> &str {
        self.parts.first().map_or("", String::as_str)
    }

    /// The program and arguments with `text` in place of each placeholder.
    ///
    /// An argument that is only a placeholder is left out when there are no
    /// words, so a script sees no argument rather than an empty one. Inside a
    /// web address the words are percent-encoded. With no placeholder the
    /// words go last, unless `append` is off or there are none.
    pub(crate) fn fill(&self, text: &str, append: bool) -> (String, Vec<String>) {
        let mut args: Vec<String> = self
            .parts
            .iter()
            .skip(1)
            .filter(|p| !(text.is_empty() && PLACEHOLDERS.contains(&p.as_str())))
            .map(|p| if is_web_address(p) { fill(p, &percent_encode(text)) } else { fill(p, text) })
            .collect();
        if append && !text.is_empty() && !self.parts.iter().any(|p| has_placeholder(p)) {
            args.push(text.to_string());
        }
        (fill(self.program(), text), args)
    }

    /// True when the words would be pasted into a shell's own script
    /// (`sh -c "echo {text}"`), where they could run as code. Quoted scripts
    /// never worked before quotes were understood, so refusing them breaks no
    /// saved command.
    pub(crate) fn puts_words_in_a_script(&self) -> bool {
        let program = self.program().rsplit(['/', '\\']).next().unwrap_or("").to_lowercase();
        let program = program.strip_suffix(".exe").unwrap_or(&program);
        SHELLS.contains(&program)
            && self.parts.iter().skip(1).any(|p| has_placeholder(p) && p.contains(char::is_whitespace))
    }
}

/// `None` when a quote is left open.
fn split_quoted(line: &str) -> Option<Vec<String>> {
    let mut parts = Vec::new();
    let mut current: Option<String> = None;
    let mut quote: Option<char> = None;
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => current.get_or_insert_default().push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                current.get_or_insert_default();
            }
            None if c.is_whitespace() => parts.extend(current.take()),
            None => current.get_or_insert_default().push(c),
        }
    }
    if quote.is_some() {
        return None;
    }
    parts.extend(current);
    Some(parts)
}

fn is_web_address(part: &str) -> bool {
    let lower = part.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// `address` with the words encoded into it, or `None` when it is not a web
/// address or the words would choose the site.
pub(crate) fn fill_web_address(address: &str, text: &str) -> Option<String> {
    let site_end = is_web_address(address).then(|| address.find("//").map(|i| i + 2))??;
    let path = site_end + address[site_end..].find(['/', '?', '#'])?;
    (!has_placeholder(&address[..path])).then(|| fill(address, &percent_encode(text)))
}

/// Everything but the characters RFC 3986 leaves unreserved, as `%XX`.
fn percent_encode(text: &str) -> String {
    text.bytes().fold(String::with_capacity(text.len()), |mut out, b| {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(line: &str, text: &str) -> Vec<String> {
        let (program, args) = CommandLine::parse(line).fill(text, true);
        std::iter::once(program).chain(args).collect()
    }

    #[test]
    fn quotes_keep_spaces_together_and_backslashes_stay() {
        assert_eq!(
            run(r#""C:\Program Files\App\app.exe" --title 'My note' {text}"#, "hi"),
            [r"C:\Program Files\App\app.exe", "--title", "My note", "hi"]
        );
        assert_eq!(run(r#"say "" {text}"#, "hi"), ["say", "", "hi"]);
    }

    #[test]
    fn an_open_quote_is_an_ordinary_character() {
        assert_eq!(run("notify-send Josh's {text}", "hi"), ["notify-send", "Josh's", "hi"]);
    }

    #[test]
    fn spoken_words_stay_in_their_own_argument() {
        assert_eq!(run("note {text}", "milk; rm x $(id) \"q\""), ["note", "milk; rm x $(id) \"q\""]);
        assert_eq!(run("note", "two words"), ["note", "two words"]);
    }

    #[test]
    fn no_words_leaves_no_empty_argument() {
        assert_eq!(run("switch-audio {text}", ""), ["switch-audio"]);
        assert_eq!(run("loginctl lock-session", ""), ["loginctl", "lock-session"]);
        assert_eq!(CommandLine::parse("a b").fill("ignored", false), ("a".into(), vec!["b".into()]));
    }

    #[test]
    fn words_in_a_web_address_are_encoded() {
        assert_eq!(
            run("xdg-open https://x.test/?q={text}", "tea & cake #1 é"),
            ["xdg-open", "https://x.test/?q=tea%20%26%20cake%20%231%20%C3%A9"]
        );
        // A path or an address said aloud is passed as it is.
        assert_eq!(run("xdg-open {text}", "https://x.test/?a=b"), ["xdg-open", "https://x.test/?a=b"]);
    }

    #[test]
    fn words_never_choose_the_site() {
        assert_eq!(fill_web_address("https://x.test/s?q={text}", "a b").as_deref(), Some("https://x.test/s?q=a%20b"));
        assert_eq!(fill_web_address("https://x.test?q={text}", "a").as_deref(), Some("https://x.test?q=a"));
        for bad in ["https://{text}", "https://{text}.test/", "~/{text}", "file:///{text}", "{text}"] {
            assert_eq!(fill_web_address(bad, "a"), None, "{bad}");
        }
    }

    #[test]
    fn words_pasted_into_a_script_are_caught() {
        for bad in [r#"sh -c "echo {text}""#, r"/bin/bash -c 'x {TEXT}'", r#"C:\W\PowerShell.exe -Command "x {text}""#]
        {
            assert!(CommandLine::parse(bad).puts_words_in_a_script(), "{bad}");
        }
        for fine in [r#"sh -c 'echo "$0"' {text}"#, r#"echo "a {text}""#, "bash /home/me/x.sh {text}"] {
            assert!(!CommandLine::parse(fine).puts_words_in_a_script(), "{fine}");
        }
    }
}
