//! Running the system's eSpeak-NG program.
//!
//! VoxCtrl does not ship it: the eSpeak voice and Inflect Micro run the copy
//! the user installed.

use anyhow::{anyhow, Result};
use std::process::{Command, ExitStatus};

use crate::helper;

#[cfg(not(target_os = "windows"))]
const MISSING: &str = "eSpeak-NG is not installed. Install it in Settings → Text-to-Speech, or install \
                       the `espeak-ng` package yourself.";
#[cfg(target_os = "windows")]
const MISSING: &str = "eSpeak-NG is not installed. Settings → Text-to-Speech has the download and the steps.";

/// `espeak-ng`, ready for arguments, or an error that says how to get it.
pub(crate) fn command() -> Result<Command> {
    let exe = voxctrl_config::find_espeak_ng().ok_or_else(|| anyhow!(MISSING))?;
    let mut cmd = Command::new(exe);
    helper::hide_console(&mut cmd);
    Ok(cmd)
}

/// The error for a run that failed.
pub(crate) fn failed(status: ExitStatus, stderr: &[u8]) -> anyhow::Error {
    if let Some(why) = helper::missing_library("eSpeak-NG", status) {
        return anyhow!(why);
    }
    let said = String::from_utf8_lossy(stderr);
    match said.trim() {
        "" => anyhow!("espeak-ng exited with status {:?}", status.code()),
        said => anyhow!("espeak-ng exited with status {:?}: {said}", status.code()),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::failed;
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;

    #[test]
    fn a_failure_with_nothing_to_say_has_no_loose_colon() {
        let status = ExitStatus::from_raw(256);
        assert_eq!(failed(status, b" \n").to_string(), "espeak-ng exited with status Some(1)");
        assert_eq!(failed(status, b"no voice\n").to_string(), "espeak-ng exited with status Some(1): no voice");
    }
}
