//! Finding executables.

use std::path::{Path, PathBuf};

/// Find the executable `name` the same way spawning it will.
///
/// This exists to answer one question — will `Command::new(name)` work? — so it
/// has to search what `Command` searches. On Unix that is `$PATH`.
///
/// On Windows it is not. `std`'s resolver appends `.exe` and then tries, in
/// order: the directory of the running executable, the system directory
/// (`System32`), the Windows directory, and only then `PATH`. Searching `PATH`
/// alone reported "not found" for anything living in the first three — every
/// tool in System32 among them — while spawning it worked. An Exec target
/// whose Test button contradicted the target actually running is how that
/// surfaced.
///
/// Note `PATHEXT` is deliberately *not* consulted: `CreateProcessW` appends
/// `.exe` and nothing else when searching, so a `.bat` or `.cmd` found by name
/// alone could not be spawned anyway, and reporting it as reachable would trade
/// one wrong answer for its mirror image.
pub fn find_in_path(name: &str) -> Option<PathBuf> {
    // "If the file name does not contain an extension, .exe is appended."
    let search_name: std::borrow::Cow<str> =
        if cfg!(target_os = "windows") && !name.contains('.') { format!("{name}.exe").into() } else { name.into() };

    let mut dirs: Vec<PathBuf> = Vec::new();

    #[cfg(target_os = "windows")]
    {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                dirs.push(parent.to_path_buf());
            }
        }
        // GetSystemDirectoryW / GetWindowsDirectoryW, without taking a Win32
        // dependency for two paths that are derived from one another.
        if let Some(root) = std::env::var_os("SystemRoot") {
            let root = PathBuf::from(root);
            dirs.push(root.join("System32"));
            dirs.push(root);
        }
    }

    if let Some(paths) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&paths));
    }

    dirs.into_iter().map(|dir| dir.join(search_name.as_ref())).find(|p| p.is_file())
}

/// The eSpeak-NG program: on the search path, or on Windows also where its
/// installer puts it.
///
/// The installer does add itself to `PATH`, but a program that was already
/// running keeps the `PATH` it started with. Looking in the folder as well lets
/// VoxCtrl use eSpeak-NG right after it is installed, without a restart.
pub fn find_espeak_ng() -> Option<PathBuf> {
    find_in_path("espeak-ng").or_else(|| {
        if !cfg!(target_os = "windows") {
            return None;
        }
        espeak_ng_in(["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"].into_iter().filter_map(std::env::var_os))
    })
}

fn espeak_ng_in(program_files: impl IntoIterator<Item = std::ffi::OsString>) -> Option<PathBuf> {
    program_files
        .into_iter()
        .map(|dir| PathBuf::from(dir).join("eSpeak NG").join("espeak-ng.exe"))
        .find(|exe| exe.is_file())
}

// ── Helper binaries ───────────────────────────────────────────────────────────

/// Find one of VoxCtrl's helper executables (`voxctrl-llm-sidecar`,
/// `voxctrl-cohere-sidecar`, `voxctrl-neutts-sidecar`): next to this
/// binary or one folder up (installed layouts and the AppImage), then a cargo
/// `target/` folder (development).
pub fn find_helper_binary(name: &str) -> Option<PathBuf> {
    let bin_name = if cfg!(target_os = "windows") { format!("{name}.exe") } else { name.to_string() };

    if let Ok(mut exe) = std::env::current_exe() {
        exe.pop();
        let p = exe.join(&bin_name);
        if p.exists() {
            return Some(p);
        }
        exe.pop();
        let p = exe.join(&bin_name);
        if p.exists() {
            return Some(p);
        }
    }

    if let Ok(cwd) = std::env::current_dir() {
        for sub in &["target/release", "target/debug", "src-tauri/target/release", "src-tauri/target/debug"] {
            let p = cwd.join(sub).join(&bin_name);
            if p.exists() {
                return Some(p);
            }
        }
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for sub in &["target/release", "target/debug"] {
        let p = root.join(sub).join(&bin_name);
        if p.exists() {
            return Some(p);
        }
    }

    None
}

#[cfg(test)]
mod espeak_tests {
    use super::*;

    #[test]
    fn espeak_is_found_where_its_windows_installer_puts_it() {
        let root = tempfile::tempdir().unwrap();
        let dirs = || [root.path().join("empty").into_os_string(), root.path().join("Program Files").into_os_string()];
        assert_eq!(espeak_ng_in(dirs()), None);

        let exe = root.path().join("Program Files").join("eSpeak NG").join("espeak-ng.exe");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"").unwrap();
        assert_eq!(espeak_ng_in(dirs()), Some(exe));
    }
}
