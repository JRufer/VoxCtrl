// Temporary: whether Windows keeps the app's notifications.
fn main() {
    println!("as PowerShell: {:?}", notify_rust::Notification::new().summary("old way").body("x").show().is_ok());
    voxctrl_inject::show_notification("new way", "y");
    std::thread::sleep(std::time::Duration::from_secs(3));
}
