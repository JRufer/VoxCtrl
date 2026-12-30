//! The programs VoxCtrl runs to speak (Piper, eSpeak-NG, audio.cpp): starting
//! them without a console window, and unpacking the ones it downloads.

use std::ffi::OsString;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

use anyhow::{Context, Result};

/// Without this a console window flashes up on Windows for every program started.
#[cfg_attr(not(target_os = "windows"), allow(unused_variables))]
pub(crate) fn hide_console(cmd: &mut Command) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
}

/// What to tell the user when Windows could not start `program` at all because
/// a system library is missing (STATUS_DLL_NOT_FOUND). `None` for any other
/// failure.
pub(crate) fn missing_library(program: &str, status: ExitStatus) -> Option<String> {
    (cfg!(target_os = "windows") && status.code() == Some(0xC000_0135_u32 as i32)).then(|| {
        format!(
            "{program} is installed but Windows cannot start it: the Microsoft Visual C++ Redistributable is \
             missing. Install it from https://aka.ms/vs/17/release/vc_redist.x64.exe and try again."
        )
    })
}

/// Ends `child` when this process ends, however it ends.
///
/// `AudioCppServer::drop` covers a clean exit only, and a speech server left
/// behind keeps its model in memory, gigabytes of it. Linux does the same with
/// `PR_SET_PDEATHSIG`; here the child joins a job that Windows closes, and
/// everything in it with it, when its last handle goes away with this process.
#[cfg(target_os = "windows")]
pub(crate) fn end_with_this_process(child: &std::process::Child) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    /// The job's handle as a number, 0 when Windows would not make one. Never
    /// closed: that it closes with the process is the point.
    static JOB: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    // SAFETY: plain Win32 calls on a handle made here and a struct that lives
    // across the call, with its real size.
    let job = *JOB.get_or_init(|| unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let set = !job.is_null()
            && SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                std::mem::size_of_val(&limits) as u32,
            ) != 0;
        if set {
            job as usize
        } else {
            0
        }
    });
    // SAFETY: both handles are open: the job's for good, the child's while `child` is borrowed.
    let assigned = job != 0 && unsafe { AssignProcessToJobObject(job as _, child.as_raw_handle() as _) } != 0;
    if !assigned {
        tracing::warn!("A speech program may keep running if VoxCtrl is stopped abruptly: it could not join a job");
    }
}

/// Makes way for a new file at `path`, also when the old one is a program that
/// is still running (an engine's resident server during an update).
///
/// Linux lets go of a running program's file name. Windows refuses to delete
/// it but allows a rename, so it steps aside as `<name>.old` and is deleted by
/// a later update.
pub(crate) fn clear_the_way(path: &Path) {
    if std::fs::remove_file(path).is_ok() || !path.exists() {
        return;
    }
    for n in 0..10 {
        let mut name = OsString::from(path.file_name().unwrap_or_default());
        name.push(if n == 0 { ".old".to_string() } else { format!(".old{n}") });
        let aside = path.with_file_name(name);
        let _ = std::fs::remove_file(&aside);
        if !aside.exists() && std::fs::rename(path, &aside).is_ok() {
            return;
        }
    }
}

/// Moves everything under `from` to the same place under `to`, over what is
/// there, running programs included. Both must be on the same disk.
pub(crate) fn move_files_into(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let dest = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            move_files_into(&entry.path(), &dest)?;
        } else {
            clear_the_way(&dest);
            std::fs::rename(entry.path(), &dest).with_context(|| format!("replace {}", dest.display()))?;
        }
    }
    Ok(())
}

/// Unpacks a zip into `dest`. `place` gives each file's path under `dest`, or
/// `None` to leave it out; it is only given paths that stay inside.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn unpack_zip(
    archive: impl Read + Seek,
    dest: &Path,
    place: impl Fn(&Path) -> Option<PathBuf>,
) -> Result<()> {
    let mut zip = zip::ZipArchive::new(archive).context("read the zip")?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let Some(rel) = entry.enclosed_name().filter(|_| entry.is_file()).and_then(|p| place(&p)) else { continue };
        let to = dest.join(rel);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        clear_the_way(&to);
        let mut file = std::fs::File::create(&to).with_context(|| format!("create {}", to.display()))?;
        std::io::copy(&mut entry, &mut file).with_context(|| format!("write {}", to.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    fn zip_of(files: &[(&str, &str)]) -> Cursor<Vec<u8>> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        let mut done = zip.finish().unwrap();
        done.set_position(0);
        done
    }

    #[test]
    fn a_zip_is_unpacked_where_told_over_what_is_there() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.exe"), "old").unwrap();
        let zip = zip_of(&[("top/a.exe", "new"), ("top/data/b", "b"), ("top/skip.py", "x"), ("../out", "x")]);
        unpack_zip(zip, dir.path(), |p| {
            (p.extension().is_none_or(|e| e != "py")).then(|| p.components().skip(1).collect())
        })
        .unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("a.exe")).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(dir.path().join("data/b")).unwrap(), "b");
        assert!(!dir.path().join("skip.py").exists());
        assert!(!dir.path().parent().unwrap().join("out").exists());
    }

    #[test]
    fn files_are_moved_over_the_old_ones_and_the_rest_stays() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        std::fs::create_dir_all(from.join("specs")).unwrap();
        std::fs::create_dir_all(to.join("specs")).unwrap();
        std::fs::write(from.join("specs/a.json"), "new").unwrap();
        std::fs::write(to.join("specs/a.json"), "old").unwrap();
        std::fs::write(to.join("mine"), "kept").unwrap();
        move_files_into(&from, &to).unwrap();
        assert_eq!(std::fs::read_to_string(to.join("specs/a.json")).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(to.join("mine")).unwrap(), "kept");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn a_running_program_can_be_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("ping.exe");
        let system = std::env::var("SystemRoot").unwrap();
        std::fs::copy(Path::new(&system).join("System32").join("ping.exe"), &exe).unwrap();
        for _ in 0..2 {
            let mut cmd = Command::new(&exe);
            hide_console(&mut cmd);
            let mut child = cmd.args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
            end_with_this_process(&child);
            clear_the_way(&exe);
            assert!(!exe.exists());
            std::fs::copy(Path::new(&system).join("System32").join("ping.exe"), &exe).unwrap();
            child.kill().unwrap();
            child.wait().unwrap();
        }
    }
}
