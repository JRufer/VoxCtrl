//! What Windows knows about the computer, for commands that answer a question
//! and for the tray icon.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

use windows_sys::Win32::Globalization::{GetLocaleInfoEx, LOCALE_ITIME, LOCALE_RETURN_NUMBER};
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows_sys::Win32::System::SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX};

/// Percent, and whether it is plugged in. `None` without a battery.
pub fn battery() -> Option<(u8, bool)> {
    // SAFETY: a plain struct for the call to fill.
    let mut status: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
        return None;
    }
    // Above 100 is "unknown", which is also what a desktop computer reports.
    (status.BatteryLifePercent <= 100).then_some((status.BatteryLifePercent, status.ACLineStatus == 1))
}

/// Free and total bytes of the disk `path` is on.
pub fn disk(path: &Path) -> Option<(u64, u64)> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: `wide` ends in a zero and outlives the call.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
    (ok != 0).then_some((free, total))
}

/// Available and total bytes of memory.
pub fn memory() -> Option<(u64, u64)> {
    // SAFETY: a plain struct for the call to fill, which wants its own size.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    (unsafe { GlobalMemoryStatusEx(&mut status) } != 0).then_some((status.ullAvailPhys, status.ullTotalPhys))
}

pub fn uptime() -> Option<Duration> {
    Some(Duration::from_millis(unsafe { GetTickCount64() }))
}

/// Whether the clock is set to 15:05 rather than 3:05 PM.
pub fn clock_24h() -> bool {
    let mut value = 0u32;
    // SAFETY: with LOCALE_RETURN_NUMBER the buffer is one u32, counted in u16s.
    let written = unsafe {
        GetLocaleInfoEx(std::ptr::null(), LOCALE_ITIME | LOCALE_RETURN_NUMBER, (&mut value as *mut u32).cast(), 2)
    };
    written != 0 && value == 1
}

/// Whether the taskbar is light. Not the same as light apps: Windows' "Custom"
/// colour mode sets the two separately.
pub fn light_taskbar() -> bool {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let name = wide("SystemUsesLightTheme");
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: both strings end in a zero, and `size` is the size of `value`.
    let error = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    error == 0 && value == 1
}

/// How many pixels across Windows shows a tray icon on the main taskbar: 16, or
/// more on a screen with scaling.
pub fn tray_icon_size() -> u32 {
    use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, SM_CXSMICON};

    let class: Vec<u16> = "Shell_TrayWnd".encode_utf16().chain([0]).collect();
    // SAFETY: `class` ends in a zero; a window that isn't there gives a DPI of 0.
    let size = unsafe {
        let dpi = GetDpiForWindow(FindWindowW(class.as_ptr(), std::ptr::null()));
        GetSystemMetricsForDpi(SM_CXSMICON, if dpi == 0 { 96 } else { dpi })
    };
    u32::try_from(size).unwrap_or(0).clamp(16, 64)
}

/// The name Windows files VoxCtrl's notifications under, the same one the
/// installer gives the Start menu shortcut.
const APP_ID: &str = "ai.voxctrl.app";

/// Tell Windows who [`APP_ID`] is, and return it. A notification sent under a
/// name Windows doesn't know is dropped without an error, and the shortcut that
/// would introduce it can be missing or deleted.
pub fn notification_app_id() -> Option<&'static str> {
    use windows_sys::Win32::System::Registry::{RegSetKeyValueW, REG_SZ};

    static KNOWN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let known = *KNOWN.get_or_init(|| {
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let key = wide(&format!(r"Software\Classes\AppUserModelId\{APP_ID}"));
        let (name, value) = (wide("DisplayName"), wide("VoxCtrl"));
        // SAFETY: the strings end in a zero, and the size is that of `value` in bytes.
        let error = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        };
        if error != 0 {
            tracing::warn!("Windows would not register VoxCtrl for notifications (error {error})");
        }
        error == 0
    });
    known.then_some(APP_ID)
}
