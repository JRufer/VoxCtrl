// Temporary: what Windows does with a page opened from a background app.
#[cfg(target_os = "windows")]
fn main() {
    let way = std::env::args().nth(1).unwrap();
    let url = std::env::args().nth(2).unwrap();
    std::thread::spawn(move || {
        if way == "com" {
            unsafe { windows_sys::Win32::System::Com::CoInitializeEx(std::ptr::null(), 6) };
        }
        if way == "new" {
            println!("new open: {:?}", voxctrl_winput::open(&url));
        } else {
            let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
            let (v, u) = (w("open"), w(&url));
            let n = std::ptr::null();
            let code = unsafe {
                windows_sys::Win32::UI::Shell::ShellExecuteW(std::ptr::null_mut(), v.as_ptr(), u.as_ptr(), n, n, 1)
            };
            println!("{way} open: code {}", code as usize);
        }
    })
    .join()
    .unwrap();
    std::thread::sleep(std::time::Duration::from_secs(8));
}
#[cfg(not(target_os = "windows"))]
fn main() {}
