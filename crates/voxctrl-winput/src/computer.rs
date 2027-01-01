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
