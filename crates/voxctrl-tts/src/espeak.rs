//! Running the system's eSpeak-NG program.
//!
//! VoxCtrl does not ship it: the eSpeak voice and Inflect Micro run the copy
//! the user installed.

use anyhow::{anyhow, Result};
use std::process::{Command, ExitStatus};

#[cfg(not(target_os = "windows"))]
const MISSING: &str = "eSpeak-NG is not installed. Install it in Settings → Text-to-Speech, or install \
                       the `espeak-ng` package yourself.";
#[cfg(target_os = "windows")]
const MISSING: &str = "eSpeak-NG is not installed. Settings → Text-to-Speech has the download and the steps.";

/// `espeak-ng`, ready for arguments, or an error that says how to get it.
pub(crate) fn command() -> Result<Command> {
    let exe = voxctrl_config::find_espeak_ng().ok_or_else(|| anyhow!(MISSING))?;
    #[allow(unused_mut)]
    let mut cmd = Command::new(exe);
    // Without this a console window flashes up for every sentence.
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    Ok(cmd)
}

/// The error for a run that failed.
pub(crate) fn failed(status: ExitStatus, stderr: &[u8]) -> anyhow::Error {
    // STATUS_DLL_NOT_FOUND: Windows could not start it at all.
    if cfg!(target_os = "windows") && status.code() == Some(0xC000_0135_u32 as i32) {
        return anyhow!(
            "eSpeak-NG is installed but Windows cannot start it: the Microsoft Visual C++ Redistributable is \
             missing. Install it from https://aka.ms/vs/17/release/vc_redist.x64.exe and try again."
        );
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
