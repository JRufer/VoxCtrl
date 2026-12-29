//! Hugging Face credentials.
//!
//! Every file VoxCtrl downloads is in a public repository, so it asks for no
//! access token and stores none. A user who has exported `HF_TOKEN` for their
//! own reasons (a higher rate limit, say) still has it sent.

/// The environment variable Hugging Face tools read.
const HF_TOKEN_ENV: &str = "HF_TOKEN";

/// The token exported into the environment, if there is a usable one. An empty
/// or whitespace-only value counts as absent.
pub(crate) fn hf_token_from_env() -> Option<String> {
    std::env::var(HF_TOKEN_ENV).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

/// The error for a download Hugging Face answers with 401 or 403. For a public
/// repository the likeliest cause is an exported token that is no longer valid.
pub(crate) fn refused(repo: &str) -> anyhow::Error {
    refusal(repo, hf_token_from_env().is_some())
}

fn refusal(repo: &str, sent_token: bool) -> anyhow::Error {
    if sent_token {
        anyhow::anyhow!(
            "Hugging Face did not accept the token in your {HF_TOKEN_ENV} environment variable for {repo}. \
             VoxCtrl doesn't need one: unset {HF_TOKEN_ENV}, restart VoxCtrl and download again."
        )
    } else {
        anyhow::anyhow!("Hugging Face refused the download from {repo}. Try again later.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_blames_the_environment_token_only_when_one_was_sent() {
        assert!(refusal("some/repo", true).to_string().contains("unset HF_TOKEN"));
        assert!(!refusal("some/repo", false).to_string().contains("HF_TOKEN"));
    }
}
